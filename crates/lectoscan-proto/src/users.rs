//! The scanner's user and profile list (0x0100 read, 0x0110 write), how to add Lectoscan and its
//! profiles to it, and the profile selected on the panel (0x0200).
//!
//! Rules learnt on the iX1600 (see `docs/protocol/ix1600-notes.md`): existing users and profiles must
//! stay unchanged and in place, `select` can only be changed on the panel, profiles are stored per
//! selected user, and ScanSnap Home writes the keys as `conn_user{select, users}`, `profiles`, `version`.

use std::net::Ipv4Addr;

use crate::network_folder::{self, NetworkFolder};
use serde_json::{Map, Value, json};

/// Name shown on the touch panel for our user and profile.
pub const NAME: &str = "Lectoscan";
/// The app's old name: a user paired before the rename is still shown with it until
/// [`build_renamed_list`] gives it [`NAME`]; until then every write keeps it.
pub const OLD_NAME: &str = "Onyxscan";

/// What identifies Lectoscan in the list.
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
    /// Our host ID belongs to an entry that is not Lectoscan (e.g. the borrowed ScanSnap Home identity).
    #[error(
        "the identity belongs to another computer on the scanner; use an identity of Lectoscan's own"
    )]
    ForeignHost,
    /// Our user ID owns a profile that is not ours.
    #[error("the user ID owns profiles of someone else; use an identity of Lectoscan's own")]
    ForeignProfile,
    /// The new list would change an existing entry (should never happen; checked anyway).
    #[error("the new list would change existing entries ({0}); nothing written")]
    Unsafe(&'static str),
    /// Profiles can only be written while Lectoscan is the user selected on the panel; otherwise
    /// they would land in another user's list.
    #[error("Lectoscan is not the user selected on the panel; nothing written")]
    NotSelected,
    /// The profiles to write are not usable (no profiles, a profile ID twice, ...).
    #[error("profiles for the panel unusable ({0}); nothing written")]
    InvalidProfile(&'static str),
    /// Renaming: our user is not shown with the old name on the scanner.
    #[error("the scanner does not show this computer as Onyxscan; nothing written")]
    NotOldName,
}

/// Host ID of the user selected on the panel.
pub fn selected_host(list: &Value) -> Option<&str> {
    list.get("conn_user")?.get("select")?.get("id")?.as_str()
}

/// Our entry in `users`, if there is one.
fn own_user<'a>(users: &'a [Value], me: &OwnUser) -> Option<&'a Value> {
    users
        .iter()
        .find(|u| u.get("host_id").and_then(Value::as_str) == Some(me.host_id_hex))
}

/// The name our user has on the scanner: [`OLD_NAME`] while the scanner shows that one, else
/// [`NAME`] (also for a new entry).
fn own_name(users: &[Value], me: &OwnUser) -> &'static str {
    match own_user(users, me)
        .and_then(|u| u.get("name"))
        .and_then(Value::as_str)
    {
        Some(OLD_NAME) => OLD_NAME,
        _ => NAME,
    }
}

/// Whether `list` (as 0x0100 returns it) shows our user, by its host ID `host_hex`, with the
/// app's old name [`OLD_NAME`].
pub fn shows_old_name(list: &Value, host_hex: &str) -> bool {
    list.get("conn_user")
        .and_then(|c| c.get("users"))
        .and_then(Value::as_array)
        .is_some_and(|users| {
            users.iter().any(|u| {
                u.get("host_id")
                    .and_then(Value::as_str)
                    .is_some_and(|h| h.eq_ignore_ascii_case(host_hex))
                    && u.get("name").and_then(Value::as_str) == Some(OLD_NAME)
            })
        })
}

fn own_entry(me: &OwnUser, name: &str) -> Value {
    json!({"name": name, "app_ver": 1, "prof_stat": 1, "scloud_user": "",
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

/// Whether a new profile of ours may start as a copy of `p`: a plain profile with scan settings.
/// A ScanSnap Cloud profile (the scanner lists one shared with other users under every user) may
/// not: the copy would carry its account's sign-in data, and an iX1600 was seen accepting such
/// copies without keeping them.
fn copyable(p: &Value) -> bool {
    p.get("scan_info").is_some()
        && p.get("scloud_info").is_none()
        && p.get("isScanSnapCloud").and_then(Value::as_bool) != Some(true)
        && p.get("prof_type").is_none_or(|t| t.as_i64() == Some(0))
}

fn own_profile(me: &OwnUser, template: &Value, disp_order: i64, name: &str) -> Value {
    let mut p = template.clone();
    if let Some(o) = p.as_object_mut() {
        for (k, v) in [
            ("prof_id", json!(me.prof_id)),
            ("prof_name", json!(name)),
            ("prof_desc", json!("")),
            ("user_name", json!(name)),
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

/// The parts of a current list every write needs, after the checks every write makes: our host ID
/// is not taken by someone else's entry, and every profile with our user ID carries one of our
/// profile IDs (and none of ours belongs to someone else).
struct Current<'a> {
    select: &'a Value,
    users: &'a [Value],
    profiles: &'a [Value],
}

fn prof_id_of(p: &Value) -> Option<&str> {
    p.get("prof_id").and_then(Value::as_str)
}

fn parse_current<'a>(current: &'a Value, me: &OwnUser) -> Result<Current<'a>, ListError> {
    let conn = current
        .get("conn_user")
        .and_then(Value::as_object)
        .ok_or(ListError::MissingConnUser)?;
    let select = conn.get("select").ok_or(ListError::MissingSelect)?;
    let users = conn
        .get("users")
        .and_then(Value::as_array)
        .ok_or(ListError::MissingConnUser)?;
    let profiles = current
        .get("profiles")
        .and_then(Value::as_array)
        .ok_or(ListError::MissingProfiles)?;
    if users.iter().any(|u| {
        u.get("host_id").and_then(Value::as_str) == Some(me.host_id_hex)
            && !matches!(u.get("name").and_then(Value::as_str), Some(NAME | OLD_NAME))
    }) {
        return Err(ListError::ForeignHost);
    }
    let owner = |p: &Value| p.get("user_id").and_then(Value::as_str) == Some(me.user_id);
    let own_id = |p: &Value| prof_id_of(p).is_some_and(|id| is_own_prof_id(me.prof_id, id));
    if profiles.iter().any(|p| owner(p) != own_id(p)) {
        return Err(ListError::ForeignProfile);
    }
    Ok(Current {
        select,
        users,
        profiles,
    })
}

/// The user list with our entry in its place (appended if new), checked entry by entry against
/// the original: every old user stays as it was, except our own entry, which may be refreshed in
/// place (keeping the name it has there, see [`own_name`]); at most our entry is appended.
fn users_with_own_entry(old: &[Value], me: &OwnUser) -> Result<Vec<Value>, ListError> {
    let ours = |u: &Value| u.get("host_id").and_then(Value::as_str) == Some(me.host_id_hex);
    let entry = own_entry(me, own_name(old, me));
    let mut users: Vec<Value> = old
        .iter()
        .map(|u| if ours(u) { entry.clone() } else { u.clone() })
        .collect();
    if !users.contains(&entry) {
        users.push(entry.clone());
    }
    let ok = (users.len() == old.len() || users.len() == old.len() + 1)
        && old
            .iter()
            .zip(&users)
            .all(|(o, n)| if ours(o) { n == &entry } else { n == o })
        && users[old.len()..].iter().all(|u| u == &entry);
    if ok {
        Ok(users)
    } else {
        Err(ListError::Unsafe("users"))
    }
}

/// Compact JSON in the key order ScanSnap Home writes.
fn compact_list(
    current: &Value,
    select: &Value,
    users: Vec<Value>,
    profiles: Vec<Value>,
) -> String {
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
    Value::Object(out).to_string()
}

fn max_disp_order<'a>(profiles: impl IntoIterator<Item = &'a Value>) -> i64 {
    profiles
        .into_iter()
        .filter_map(|p| p.get("disp_order")?.as_i64())
        .max()
        .unwrap_or(0)
}

/// Compact JSON for 0x0110: the current list with Lectoscan's user entry in its place (appended if
/// new). Our profile (the identity's `prof_id`) is added only when our user is the one selected on
/// the panel, because profiles belong to the selected user. `template` is used for a new profile
/// when the list has no own profile; otherwise the first plain (not cloud) profile with `scan_info`,
/// else a built-in one. Other Lectoscan profiles written by [`build_panel_list`] stay as they are.
pub fn build_list(
    current: &Value,
    me: &OwnUser,
    template: Option<&Value>,
) -> Result<String, ListError> {
    let cur = parse_current(current, me)?;
    let users = users_with_own_entry(cur.users, me)?;

    let is_own_profile = |p: &Value| prof_id_of(p) == Some(me.prof_id);
    let others: Vec<Value> = cur
        .profiles
        .iter()
        .filter(|p| !is_own_profile(p))
        .cloned()
        .collect();
    let profiles = if selected_host(current) == Some(me.host_id_hex) {
        let tpl = cur
            .profiles
            .iter()
            .find(|p| is_own_profile(p) && copyable(p))
            .or(template)
            .or_else(|| others.iter().find(|p| copyable(p)))
            .cloned()
            .unwrap_or_else(builtin_template);
        let order = max_disp_order(&others) + 1;
        let mut v = others.clone();
        v.push(own_profile(me, &tpl, order, own_name(cur.users, me)));
        v
    } else {
        cur.profiles.to_vec()
    };

    // Profiles: either unchanged, or the old list without our own profile plus our profile at the end.
    let profiles_ok = profiles == cur.profiles
        || profiles.len() == others.len() + 1
            && profiles.iter().zip(&others).all(|(new, old)| new == old)
            && profiles.last().is_some_and(is_own_profile);
    if !profiles_ok {
        return Err(ListError::Unsafe("profiles"));
    }
    Ok(compact_list(current, cur.select, users, profiles))
}

/// Whether `list` has profiles but names no computers at all. An iX1500 gives such a list after
/// ScanSnap Home wrote it (seen by an owner, scansnack issue 19 and pull request 38).
pub fn has_no_users(list: &Value) -> bool {
    list.get("conn_user").is_none() && list.get("profiles").is_some_and(Value::is_array)
}

/// Whether nobody is selected on the panel: a scanner that is new or was reset names no computer, and
/// an iX1500 offers none for choosing that has no profile yet (Lectoscan issue #18, #19).
pub fn nobody_selected(list: &Value) -> bool {
    selected_host(list).is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b == b'0'))
}

/// Compact JSON for 0x0110 on a list that [`has_no_users`] or where [`nobody_selected`]: every other
/// computer and profile stays as it is and in its place, our user comes after them, nobody is selected,
/// and our profile comes at the end. An iX1500 was seen taking lists like these and scanning with them
/// (scansnack pull request 38); as nobody can be selected on its panel before, the profile cannot wait
/// for that here.
pub fn build_first_list(current: &Value, me: &OwnUser) -> Result<String, ListError> {
    let mut list = current.clone();
    if has_no_users(current) {
        list["conn_user"] = json!({"select": {"id": "0000000000000000", "kind": 0}, "users": []});
    } else if !nobody_selected(current) {
        return Err(ListError::Unsafe("conn_user"));
    }
    let cur = parse_current(&list, me)?;
    let users = users_with_own_entry(cur.users, me)?;
    let is_own = |p: &Value| prof_id_of(p) == Some(me.prof_id);
    let mut profiles: Vec<Value> = cur
        .profiles
        .iter()
        .filter(|p| !is_own(p))
        .cloned()
        .collect();
    let template = profiles.iter().find(|p| copyable(p)).cloned();
    let order = max_disp_order(&profiles) + 1;
    let template = template.unwrap_or_else(builtin_template);
    profiles.push(own_profile(me, &template, order, own_name(cur.users, me)));
    Ok(compact_list(current, cur.select, users, profiles))
}

/// Default icon of a Lectoscan profile on the panel (the document icon of the built-in profile).
pub const DEFAULT_ICON_ID: u32 = 7;
/// Default colour of a Lectoscan profile on the panel (as Lectoscan's single profile has it).
pub const DEFAULT_COLOR_ID: u32 = 2;

/// One Lectoscan profile as the scanner's touch panel shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelProfile {
    /// Profile ID (32 hex): the identity's own one, or one from [`panel_prof_id`].
    pub prof_id: String,
    /// Name shown on the panel.
    pub name: String,
    /// Icon on the panel.
    pub icon_id: u32,
    /// Colour of the icon on the panel.
    pub color_id: u32,
    /// Resolution in dpi: 150, 200, 300 or 600.
    pub dpi: u16,
    /// Colour (otherwise grey).
    pub color: bool,
    /// Both sides (otherwise the front only).
    pub duplex: bool,
    /// The shared folder the scanner saves to by itself, without a computer; `None` for a
    /// profile Lectoscan scans with.
    pub folder: Option<NetworkFolder>,
}

impl PanelProfile {
    /// A profile with the default icon and colour.
    pub fn new(prof_id: &str, name: &str, dpi: u16, color: bool, duplex: bool) -> PanelProfile {
        PanelProfile {
            prof_id: prof_id.to_owned(),
            name: name.to_owned(),
            icon_id: DEFAULT_ICON_ID,
            color_id: DEFAULT_COLOR_ID,
            dpi,
            color,
            duplex,
            folder: None,
        }
    }
}

/// ScanSnap's name for a resolution in dpi (`resolution` in `scan_info`).
pub fn resolution_name(dpi: u16) -> Option<&'static str> {
    match dpi {
        150 => Some("normal"),
        200 => Some("fine"),
        300 => Some("superfine"),
        600 => Some("excellent"),
        _ => None,
    }
}

/// The dpi of a ScanSnap resolution name; `None` for `auto` and unknown names.
pub fn resolution_dpi(name: &str) -> Option<u16> {
    [150, 200, 300, 600]
        .into_iter()
        .find(|&d| resolution_name(d) == Some(name))
}

/// 64-bit FNV-1a: fixed for all time, unlike the standard library's hasher.
fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// First half of every derived profile ID: the identity's first 16 hex digits, or a hash of it
/// when it is not 32 hex digits (test identities).
fn family_prefix(identity_prof_id: &str) -> String {
    let is_hex32 =
        identity_prof_id.len() == 32 && identity_prof_id.bytes().all(|b| b.is_ascii_hexdigit());
    if is_hex32 {
        identity_prof_id[..16].to_ascii_lowercase()
    } else {
        format!("{:016x}", fnv1a64(identity_prof_id.as_bytes()))
    }
}

/// The panel's profile ID for one app profile: 32 hex digits, the identity's prefix followed by a
/// hash of `app_profile_id`. It depends on nothing else, so it stays the same when the profile is
/// renamed or the profiles are reordered, and [`is_own_prof_id`] recognises it as Lectoscan's.
/// The default profile may use `identity_prof_id` itself instead, so that the profile PC scans
/// select (0x0610) stays on the scanner.
pub fn panel_prof_id(identity_prof_id: &str, app_profile_id: &str) -> String {
    format!(
        "{}{:016x}",
        family_prefix(identity_prof_id),
        fnv1a64(app_profile_id.as_bytes())
    )
}

/// Whether `prof_id` is one of Lectoscan's: the identity's own or one from [`panel_prof_id`].
pub fn is_own_prof_id(identity_prof_id: &str, prof_id: &str) -> bool {
    prof_id == identity_prof_id
        || prof_id.len() == 32
            && prof_id.bytes().all(|b| b.is_ascii_hexdigit())
            && prof_id[..16].eq_ignore_ascii_case(&family_prefix(identity_prof_id))
}

fn check_panel_profiles(me: &OwnUser, profiles: &[PanelProfile]) -> Result<(), ListError> {
    if profiles.is_empty() {
        return Err(ListError::InvalidProfile("no profiles"));
    }
    for (i, p) in profiles.iter().enumerate() {
        if !is_own_prof_id(me.prof_id, &p.prof_id) {
            return Err(ListError::InvalidProfile(
                "profile ID not derived from the identity",
            ));
        }
        if profiles[..i].iter().any(|q| q.prof_id == p.prof_id) {
            return Err(ListError::InvalidProfile("profile ID used twice"));
        }
        if p.name.trim().is_empty() {
            return Err(ListError::InvalidProfile("profile without a name"));
        }
        if resolution_name(p.dpi).is_none() {
            return Err(ListError::InvalidProfile(
                "resolution not 150, 200, 300 or 600 dpi",
            ));
        }
        if let Some(f) = &p.folder {
            // scans started from the computer select this ID: it has to stay an ordinary profile
            if p.prof_id == me.prof_id {
                return Err(ListError::InvalidProfile(
                    "the main profile cannot save to a network folder",
                ));
            }
            if f.server.trim().is_empty() || !f.path.starts_with('/') || f.path.len() < 2 {
                return Err(ListError::InvalidProfile(
                    "network folder without an address",
                ));
            }
        }
    }
    Ok(())
}

fn panel_profile_value(
    me: &OwnUser,
    p: &PanelProfile,
    template: &Value,
    disp_order: i64,
    user_name: &str,
) -> Value {
    let mut v = template.clone();
    let Some(o) = v.as_object_mut() else {
        return panel_profile_value(me, p, &builtin_template(), disp_order, user_name);
    };
    for (k, val) in [
        ("prof_id", json!(p.prof_id)),
        ("prof_name", json!(p.name)),
        ("prof_desc", json!("")),
        ("user_name", json!(user_name)),
        ("user_id", json!(me.user_id)),
        ("host_address", json!(me.host_ip.to_string())),
        ("icon_id", json!(p.icon_id)),
        ("color_id", json!(p.color_id)),
        ("disp_order", json!(disp_order)),
    ] {
        o.insert(k.to_owned(), val);
    }
    if let Some(f) = &p.folder {
        for (k, val) in [
            ("prof_type", json!(network_folder::PROF_TYPE)),
            ("prof_revision", json!(1)),
            ("isScanSnapCloud", json!(false)),
            ("network_folder_info", f.info(me.host_id_hex)),
            ("scan_info", f.scan_info()),
        ] {
            o.insert(k.to_owned(), val);
        }
    }
    let usable = o
        .get("scan_info")
        .and_then(Value::as_array)
        .is_some_and(|a| a.first().is_some_and(Value::is_object));
    if !usable {
        o.insert("scan_info".into(), builtin_template()["scan_info"].clone());
    }
    if let Some(info) = o
        .get_mut("scan_info")
        .and_then(|s| s.get_mut(0))
        .and_then(Value::as_object_mut)
    {
        let resolution = resolution_name(p.dpi).unwrap_or("superfine");
        info.insert("resolution".into(), json!(resolution));
        info.insert(
            "color_mode".into(),
            json!(if p.color { "color" } else { "gray" }),
        );
        info.insert(
            "paper_handling".into(),
            json!(if p.duplex { "both" } else { "single" }),
        );
    }
    v
}

/// Compact JSON for 0x0110 with several Lectoscan profiles: the current list with Lectoscan's user
/// entry in its place (appended if new), every profile that is not ours unchanged and in place,
/// our old profiles removed and `profiles` appended in their order, after the others'
/// `disp_order`. Only when our user is the one selected on the panel (profiles belong to the
/// selected user); otherwise [`ListError::NotSelected`]. A profile that existed already keeps the
/// rest of its fields; a new one starts from `template`, else the first plain (not cloud) profile with
/// `scan_info`, else the built-in one.
pub fn build_panel_list(
    current: &Value,
    me: &OwnUser,
    profiles: &[PanelProfile],
    template: Option<&Value>,
) -> Result<String, ListError> {
    let cur = parse_current(current, me)?;
    if selected_host(current) != Some(me.host_id_hex) {
        return Err(ListError::NotSelected);
    }
    check_panel_profiles(me, profiles)?;
    let users = users_with_own_entry(cur.users, me)?;

    let ours = |p: &Value| prof_id_of(p).is_some_and(|id| is_own_prof_id(me.prof_id, id));
    let others: Vec<Value> = cur.profiles.iter().filter(|p| !ours(p)).cloned().collect();
    let fallback = template
        .or_else(|| others.iter().find(|p| copyable(p)))
        .cloned()
        .unwrap_or_else(builtin_template);
    let builtin = builtin_template();
    let first_order = max_disp_order(&others) + 1;
    let mut out = others.clone();
    for (i, p) in profiles.iter().enumerate() {
        // a network folder profile has all its fields from Lectoscan; `copyable` keeps one from
        // becoming the start of an ordinary profile
        let old = cur
            .profiles
            .iter()
            .find(|old| prof_id_of(old) == Some(p.prof_id.as_str()) && copyable(old))
            .unwrap_or(&fallback);
        let tpl = if p.folder.is_some() { &builtin } else { old };
        let order = first_order + i64::try_from(i).unwrap_or(i64::MAX - first_order);
        out.push(panel_profile_value(
            me,
            p,
            tpl,
            order,
            own_name(cur.users, me),
        ));
    }

    // Safety against the original: the profiles that are not ours, unchanged and in their order,
    // then exactly the requested ones, each owned by our user.
    let new_own = &out[others.len()..];
    let profiles_ok = out.len() == others.len() + profiles.len()
        && out
            .iter()
            .zip(cur.profiles.iter().filter(|p| !ours(p)))
            .all(|(n, o)| n == o)
        && new_own.iter().zip(profiles).all(|(n, p)| {
            prof_id_of(n) == Some(p.prof_id.as_str())
                && n.get("user_id").and_then(Value::as_str) == Some(me.user_id)
        });
    if !profiles_ok {
        return Err(ListError::Unsafe("profiles"));
    }
    Ok(compact_list(current, cur.select, users, out))
}

/// The scanner's list as text for a backup file: the accounts in Lectoscan's own network folder
/// profiles are emptied (Lectoscan can write them again), everything else stays. The text itself
/// when there is nothing to empty.
pub fn backup_text(text: &str, list: &Value, identity_prof_id: &str) -> String {
    let mut list = list.clone();
    let mut emptied = false;
    for p in list
        .get_mut("profiles")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if !prof_id_of(p).is_some_and(|id| is_own_prof_id(identity_prof_id, id)) {
            continue;
        }
        if let Some(info) = p
            .get_mut("network_folder_info")
            .and_then(Value::as_object_mut)
        {
            for k in ["user", "password"] {
                info.insert(k.to_owned(), json!(""));
            }
            emptied = true;
        }
    }
    if emptied {
        list.to_string()
    } else {
        text.to_owned()
    }
}

/// Compact JSON for 0x0110 that shows our user, paired under the app's old name, as [`NAME`]:
/// our user entry gets the new name and our profiles the new `user_name` (and a profile named
/// [`OLD_NAME`] the new name); every other entry and field stays as it is. Only when the scanner
/// shows our user as [`OLD_NAME`]; otherwise [`ListError::NotOldName`].
pub fn build_renamed_list(current: &Value, me: &OwnUser) -> Result<String, ListError> {
    let cur = parse_current(current, me)?;
    if own_name(cur.users, me) != OLD_NAME {
        return Err(ListError::NotOldName);
    }
    let ours_user = |u: &Value| u.get("host_id").and_then(Value::as_str) == Some(me.host_id_hex);
    let users: Vec<Value> = cur
        .users
        .iter()
        .map(|u| {
            let mut u = u.clone();
            if ours_user(&u)
                && let Some(o) = u.as_object_mut()
            {
                o.insert("name".into(), json!(NAME));
            }
            u
        })
        .collect();
    let ours = |p: &Value| p.get("user_id").and_then(Value::as_str) == Some(me.user_id);
    let profiles: Vec<Value> = cur
        .profiles
        .iter()
        .map(|p| {
            let mut p = p.clone();
            if ours(&p)
                && let Some(o) = p.as_object_mut()
            {
                o.insert("user_name".into(), json!(NAME));
                if o.get("prof_name").and_then(Value::as_str) == Some(OLD_NAME) {
                    o.insert("prof_name".into(), json!(NAME));
                }
            }
            p
        })
        .collect();

    // Safety against the original: the same entries in the same places, others unchanged, and
    // ours changed in nothing but the names.
    let without = |v: &Value, keys: &[&str]| {
        let mut v = v.clone();
        if let Some(o) = v.as_object_mut() {
            for k in keys {
                o.remove(*k);
            }
        }
        v
    };
    let users_ok = users.len() == cur.users.len()
        && users.iter().zip(cur.users).all(|(n, o)| {
            if ours_user(o) {
                without(n, &["name"]) == without(o, &["name"])
            } else {
                n == o
            }
        });
    let profiles_ok = profiles.len() == cur.profiles.len()
        && profiles.iter().zip(cur.profiles).all(|(n, o)| {
            if ours(o) {
                without(n, &["user_name", "prof_name"]) == without(o, &["user_name", "prof_name"])
            } else {
                n == o
            }
        });
    if !users_ok {
        return Err(ListError::Unsafe("users"));
    }
    if !profiles_ok {
        return Err(ListError::Unsafe("profiles"));
    }
    Ok(compact_list(current, cur.select, users, profiles))
}

/// The profile selected on the panel, from the reply to 0x0200.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedProfile {
    /// Profile ID.
    pub prof_id: String,
    /// Name shown on the panel.
    pub name: String,
    /// Owner of the profile, if the reply names it.
    pub user_id: Option<String>,
    /// Resolution in dpi, if it is one of the four fixed ones.
    pub dpi: Option<u16>,
    /// Colour (`true`) or grey (`false`); `None` for auto, black and white or unknown.
    pub color: Option<bool>,
    /// Both sides (`true`) or the front only (`false`), if known.
    pub duplex: Option<bool>,
}

/// Reads the reply to 0x0200 (`{"profiles":[ … ], "version": …}`): the first profile is the one
/// selected on the panel. `Ok(None)` when the list is empty.
pub fn parse_selected_profile(reply: &Value) -> Result<Option<SelectedProfile>, ListError> {
    let list = reply
        .get("profiles")
        .and_then(Value::as_array)
        .ok_or(ListError::MissingProfiles)?;
    let Some(p) = list.first() else {
        return Ok(None);
    };
    let text = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_owned);
    let prof_id = text(p.get("prof_id")).ok_or(ListError::MissingProfiles)?;
    let info = p.get("scan_info").and_then(|s| s.get(0));
    let field = |k: &str| info.and_then(|i| i.get(k)).and_then(Value::as_str);
    Ok(Some(SelectedProfile {
        prof_id,
        name: text(p.get("prof_name")).unwrap_or_default(),
        user_id: text(p.get("user_id")),
        dpi: field("resolution").and_then(resolution_dpi),
        color: match field("color_mode") {
            Some("color") => Some(true),
            Some("gray") => Some(false),
            _ => None,
        },
        duplex: match field("paper_handling") {
            Some("both") => Some(true),
            Some("single") => Some(false),
            _ => None,
        },
    }))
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
    fn a_list_without_computers_keeps_its_profiles_and_gets_ours() {
        let mut cur = list("aaaaaaaaaaaaaaaa");
        cur.as_object_mut().unwrap().remove("conn_user");
        cur["version"] = json!(1);
        let me = me();
        assert!(has_no_users(&cur) && !has_no_users(&list("aaaaaaaaaaaaaaaa")));
        let out = parse(&build_first_list(&cur, &me).unwrap());
        assert_eq!(out["version"], 1, "as read");
        assert_eq!(
            out["conn_user"]["select"],
            json!({"id": "0000000000000000", "kind": 0})
        );
        let users = out["conn_user"]["users"].as_array().unwrap();
        assert_eq!(
            (users.len(), &users[0]["host_id"]),
            (1, &json!(me.host_id_hex))
        );
        let profiles = out["profiles"].as_array().unwrap();
        assert_eq!(profiles[..2], cur["profiles"].as_array().unwrap()[..]);
        assert_eq!(
            (profiles.len(), &profiles[2]["prof_id"]),
            (3, &json!(me.prof_id))
        );
        // written once more: still one of ours
        let mut again = out.clone();
        again.as_object_mut().unwrap().remove("conn_user");
        let twice = parse(&build_first_list(&again, &me).unwrap());
        assert_eq!(twice["profiles"], out["profiles"]);
        // only for that kind of list, and never over somebody else's profile
        assert!(build_first_list(&list("aaaaaaaaaaaaaaaa"), &me).is_err());
        assert!(!has_no_users(&json!({"conn_user": null, "profiles": []})));
        assert!(!has_no_users(&json!({"version": 1})));
        let taken = json!({"profiles": [profile("p1", me.user_id)], "version": 1});
        assert_eq!(
            build_first_list(&taken, &me),
            Err(ListError::ForeignProfile)
        );
    }

    /// A scanner that was reset: no computer, then ours without a profile, which its panel does not
    /// offer for choosing.
    #[test]
    fn with_nobody_selected_our_profile_comes_along() {
        let me = me();
        let mut cur = json!({"conn_user": {"select": {"id": "0000000000000000", "kind": 0},
            "users": []}, "profiles": [], "version": 3});
        assert!(nobody_selected(&cur) && !nobody_selected(&list("aaaaaaaaaaaaaaaa")));
        let out = parse(&build_first_list(&cur, &me).unwrap());
        assert_eq!(out["version"], 3);
        assert_eq!(out["conn_user"]["select"], cur["conn_user"]["select"]);
        assert_eq!(out["conn_user"]["users"].as_array().unwrap().len(), 1);
        assert_eq!(out["profiles"][0]["prof_id"], me.prof_id);
        // our user stands there already, without one; others stay before it
        cur["conn_user"]["users"] = json!([{"app_ver": 1, "host_id": "aaaaaaaaaaaaaaaa",
            "name": "PC-A"}, out["conn_user"]["users"][0]]);
        cur["profiles"] = json!([profile("p1", "ua")]);
        let again = parse(&build_first_list(&cur, &me).unwrap());
        assert_eq!(again["conn_user"]["users"], cur["conn_user"]["users"]);
        assert_eq!(again["profiles"][0], cur["profiles"][0]);
        assert_eq!(again["profiles"][1]["prof_id"], me.prof_id);
        // written once more it is still one
        assert_eq!(parse(&build_first_list(&again, &me).unwrap()), again);
    }

    #[test]
    fn numbers_of_other_entries_are_written_back_as_read() {
        // found by fuzzing: a long number in another user's entry came back as a different one
        let text = r#"{"conn_user":{"select":{"id":"aaaaaaaaaaaaaaaa","kind":1},"users":[
            {"app_ver":55555555555555555555555555555555555555555555555551,"host_id":"aaaaaaaaaaaaaaaa","name":"PC-A","x":0.30000000000000004}]},
            "profiles":[],"version":3}"#;
        let cur = parse(text);
        let out = parse(&build_list(&cur, &me(), None).unwrap());
        assert_eq!(out["conn_user"]["users"][0], cur["conn_user"]["users"][0]);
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
        assert_eq!(users[3]["name"], "Lectoscan");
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
            json!({"app_ver":1,"host_id":ME,"name":"Lectoscan","icon_id":1});
        let out = parse(&build_list(&cur, &me(), None).unwrap());
        let users = out["conn_user"]["users"].as_array().unwrap();
        assert_eq!(users.len(), 3);
        assert_eq!(users[1]["host_id"], ME);
        assert_eq!(users[1]["name"], "Lectoscan");
        assert_eq!(users[0], cur["conn_user"]["users"][0]);
    }

    #[test]
    fn own_profile_written_when_we_are_selected() {
        let mut cur = list(ME);
        cur["conn_user"]["users"][2] = json!({"app_ver":1,"host_id":ME,"name":"Lectoscan"});
        cur["profiles"] = json!([]);
        let tpl = profile("tpl", "someone");
        let out = parse(&build_list(&cur, &me(), Some(&tpl)).unwrap());
        let p = &out["profiles"][0];
        assert_eq!(out["profiles"].as_array().unwrap().len(), 1);
        assert_eq!(p["prof_id"], me().prof_id);
        assert_eq!(p["user_id"], me().user_id);
        assert_eq!(p["prof_name"], "Lectoscan");
        assert_eq!(p["user_name"], "Lectoscan");
        assert_eq!(p["host_address"], "192.0.2.7");
        assert_eq!(p["color_id"], 2);
        assert_eq!(p["disp_order"], 1);
        assert_eq!(p["scan_info"], tpl["scan_info"]);
    }

    #[test]
    fn builtin_template_when_nothing_else() {
        let mut cur = list(ME);
        cur["conn_user"]["users"][0] = json!({"app_ver":1,"host_id":ME,"name":"Lectoscan"});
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
        cur["conn_user"]["users"][2] = json!({"app_ver":1,"host_id":ME,"name":"Lectoscan"});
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

    // --- the app's old name on the scanner ---

    /// A list where our user, selected, was paired as Onyxscan and has its single profile.
    fn old_name_list() -> Value {
        let mut cur = list(ME);
        cur["conn_user"]["users"][1] =
            json!({"app_ver":1,"host_id":ME,"name":OLD_NAME,"icon_id":9,"color_id":2});
        let mut own = profile(me().prof_id, me().user_id);
        own["prof_name"] = json!(OLD_NAME);
        own["user_name"] = json!(OLD_NAME);
        own["disp_order"] = json!(3);
        cur["profiles"] = json!([profile("p1", "ua"), own]);
        cur
    }

    #[test]
    fn old_name_is_ours_and_kept_by_ordinary_writes() {
        let cur = old_name_list();
        assert!(shows_old_name(&cur, ME));
        assert!(!shows_old_name(&list(ME), ME));
        let out = parse(&build_list(&cur, &me(), None).unwrap());
        assert_eq!(out["conn_user"]["users"][1]["name"], OLD_NAME);
        assert_eq!(out["profiles"][1]["user_name"], OLD_NAME);
        let set = panel_set();
        let out = parse(&build_panel_list(&cur, &me(), &set, None).unwrap());
        assert_eq!(out["conn_user"]["users"][1]["name"], OLD_NAME);
        assert_eq!(out["profiles"][1]["user_name"], OLD_NAME);
    }

    #[test]
    fn renaming_changes_only_our_names() {
        let cur = old_name_list();
        let out = parse(&build_renamed_list(&cur, &me()).unwrap());
        let users = out["conn_user"]["users"].as_array().unwrap();
        assert_eq!(users.len(), 3);
        assert_eq!(users[1]["name"], NAME);
        assert_eq!(users[1]["icon_id"], 9);
        assert_eq!(users[0], cur["conn_user"]["users"][0]);
        assert_eq!(users[2], cur["conn_user"]["users"][2]);
        assert_eq!(out["profiles"][0], cur["profiles"][0]);
        let own = &out["profiles"][1];
        assert_eq!(own["user_name"], NAME);
        assert_eq!(own["prof_name"], NAME);
        assert_eq!(own["scan_info"], cur["profiles"][1]["scan_info"]);
        assert_eq!(out["conn_user"]["select"], cur["conn_user"]["select"]);
        // a name of the user's own stays
        let mut named = old_name_list();
        named["profiles"][1]["prof_name"] = json!("Rechnungen");
        let out = parse(&build_renamed_list(&named, &me()).unwrap());
        assert_eq!(out["profiles"][1]["prof_name"], "Rechnungen");
    }

    #[test]
    fn renaming_needs_the_old_name() {
        assert_eq!(
            build_renamed_list(&selected_list(json!([])), &me()),
            Err(ListError::NotOldName)
        );
        assert_eq!(
            build_renamed_list(&list(ME), &me()),
            Err(ListError::NotOldName)
        );
        let mut foreign = old_name_list();
        foreign["conn_user"]["users"][1]["name"] = json!("PC-X");
        assert_eq!(
            build_renamed_list(&foreign, &me()),
            Err(ListError::ForeignHost)
        );
    }

    // --- several profiles on the panel ---

    /// A list with our user selected; PC-B's place is taken by our entry.
    fn selected_list(profiles: Value) -> Value {
        let mut cur = list(ME);
        cur["conn_user"]["users"][1] = json!({"app_ver":1,"host_id":ME,"name":"Lectoscan"});
        cur["profiles"] = profiles;
        cur
    }

    fn panel_set() -> Vec<PanelProfile> {
        let id = me().prof_id;
        vec![
            PanelProfile::new(id, "Dokument", 300, true, true),
            PanelProfile::new(&panel_prof_id(id, "p1a2b"), "Grau", 200, false, false),
            PanelProfile::new(&panel_prof_id(id, "p3c4d"), "Foto", 600, true, false),
        ]
    }

    fn ids(v: &Value) -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|p| p["prof_id"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn panel_profiles_written_after_the_others_in_order() {
        let cur = selected_list(json!([profile("p1", "ua"), profile("p2", "ua")]));
        let out = parse(&build_panel_list(&cur, &me(), &panel_set(), None).unwrap());
        let profiles = out["profiles"].as_array().unwrap();
        assert_eq!(profiles.len(), 5);
        assert_eq!(profiles[..2], cur["profiles"].as_array().unwrap()[..]);
        let set = panel_set();
        for (p, want) in profiles[2..].iter().zip(&set) {
            assert_eq!(p["prof_id"], want.prof_id);
            assert_eq!(p["prof_name"], want.name);
            assert_eq!(p["user_id"], me().user_id);
            assert_eq!(p["user_name"], "Lectoscan");
            assert_eq!(p["host_address"], "192.0.2.7");
            assert_eq!(p["icon_id"], DEFAULT_ICON_ID);
            assert_eq!(p["color_id"], DEFAULT_COLOR_ID);
        }
        let order: Vec<i64> = profiles[2..]
            .iter()
            .map(|p| p["disp_order"].as_i64().unwrap())
            .collect();
        assert_eq!(order, [2, 3, 4], "after the others' disp_order 1");
        let info = |i: usize| &profiles[i]["scan_info"][0];
        assert_eq!(info(2)["resolution"], "superfine");
        assert_eq!(info(2)["color_mode"], "color");
        assert_eq!(info(2)["paper_handling"], "both");
        assert_eq!(info(3)["resolution"], "fine");
        assert_eq!(info(3)["color_mode"], "gray");
        assert_eq!(info(3)["paper_handling"], "single");
        assert_eq!(info(4)["resolution"], "excellent");
        // users: our entry refreshed in place, nothing appended
        assert_eq!(out["conn_user"]["users"].as_array().unwrap().len(), 3);
        assert_eq!(out["conn_user"]["select"], cur["conn_user"]["select"]);
    }

    #[test]
    fn panel_list_keeps_foreign_profiles_in_place_around_ours() {
        // our old profiles sit between and after foreign ones; the foreign ones keep their order
        let old_own = profile(&panel_prof_id(me().prof_id, "pold"), me().user_id);
        let cur = selected_list(json!([
            profile("p1", "ua"),
            old_own,
            profile("p2", "ub"),
            profile(me().prof_id, me().user_id),
        ]));
        let out = parse(&build_panel_list(&cur, &me(), &panel_set(), None).unwrap());
        let set = panel_set();
        assert_eq!(
            ids(&out["profiles"]),
            [
                "p1",
                "p2",
                &set[0].prof_id,
                &set[1].prof_id,
                &set[2].prof_id
            ]
        );
        assert_eq!(out["profiles"][0], cur["profiles"][0]);
        assert_eq!(out["profiles"][1], cur["profiles"][2]);
    }

    #[test]
    fn our_old_profiles_not_in_the_new_set_are_removed() {
        let id = me().prof_id;
        let gone = panel_prof_id(id, "pgone");
        let cur = selected_list(json!([
            profile("p1", "ua"),
            profile(id, me().user_id),
            profile(&gone, me().user_id),
        ]));
        let only = [PanelProfile::new(id, "Dokument", 300, true, true)];
        let out = parse(&build_panel_list(&cur, &me(), &only, None).unwrap());
        assert_eq!(ids(&out["profiles"]), ["p1", id]);
    }

    #[test]
    fn existing_profile_keeps_its_other_fields() {
        let id = me().prof_id;
        let mut old = profile(id, me().user_id);
        old["feed"] = json!("manual");
        old["scan_info"][0]["doc_type"] = json!("receipt");
        let cur = selected_list(json!([old]));
        let only = [PanelProfile::new(id, "Neu", 150, false, true)];
        let out = parse(&build_panel_list(&cur, &me(), &only, None).unwrap());
        let p = &out["profiles"][0];
        assert_eq!(p["feed"], "manual");
        assert_eq!(p["prof_name"], "Neu");
        assert_eq!(p["scan_info"][0]["doc_type"], "receipt");
        assert_eq!(p["scan_info"][0]["resolution"], "normal");
        assert_eq!(p["scan_info"][0]["color_mode"], "gray");
    }

    #[test]
    fn new_profile_without_scan_info_template_gets_the_builtin_one() {
        let cur = selected_list(json!([]));
        let tpl = json!({"prof_id": "x", "scan_info": []});
        let only = [PanelProfile::new(me().prof_id, "A", 300, true, false)];
        let out = parse(&build_panel_list(&cur, &me(), &only, Some(&tpl)).unwrap());
        let info = &out["profiles"][0]["scan_info"][0];
        assert_eq!(info["paper_handling"], "single");
        assert_eq!(info["doc_type"], "document");
    }

    /// A shared cloud profile, as ScanSnap Home leaves it in every user's list (made up).
    fn cloud_profile() -> Value {
        let mut p = profile("p9", "ua");
        p["prof_type"] = json!(2);
        p["scloud_info"] = json!({"isCloudEnabled": true, "access_token": "made-up"});
        p
    }

    fn assert_plain(p: &Value) {
        assert_eq!(p["prof_type"], 0, "not a cloud profile");
        assert!(p.get("scloud_info").is_none(), "no sign-in data copied");
    }

    #[test]
    fn a_cloud_profile_is_kept_but_never_copied_into_ours() {
        let cur = selected_list(json!([cloud_profile()]));
        let one = parse(&build_list(&cur, &me(), None).unwrap());
        let set = parse(&build_panel_list(&cur, &me(), &panel_set(), None).unwrap());
        for out in [&one, &set] {
            let profiles = out["profiles"].as_array().unwrap();
            assert_eq!(profiles[0], cloud_profile(), "the other's stays as it is");
            assert!(profiles.len() > 1);
            profiles[1..].iter().for_each(assert_plain);
        }
    }

    #[test]
    fn our_profiles_copied_from_a_cloud_profile_before_are_repaired() {
        let mut bad = cloud_profile();
        bad["prof_id"] = json!(me().prof_id);
        bad["user_id"] = json!(me().user_id);
        let cur = selected_list(json!([bad]));
        let only = [PanelProfile::new(me().prof_id, "A", 300, true, true)];
        let one = parse(&build_list(&cur, &me(), None).unwrap());
        let set = parse(&build_panel_list(&cur, &me(), &only, None).unwrap());
        for out in [&one, &set] {
            assert_eq!(out["profiles"].as_array().unwrap().len(), 1);
            assert_plain(&out["profiles"][0]);
        }
    }

    #[test]
    fn panel_list_refused_when_another_user_is_selected() {
        let cur = list("aaaaaaaaaaaaaaaa");
        assert_eq!(
            build_panel_list(&cur, &me(), &panel_set(), None),
            Err(ListError::NotSelected)
        );
    }

    #[test]
    fn panel_list_refuses_foreign_profiles_and_bad_sets() {
        let id = me().prof_id;
        // a profile with our user ID but a profile ID that is not ours
        let cur = selected_list(json!([profile("p9", me().user_id)]));
        assert_eq!(
            build_panel_list(&cur, &me(), &panel_set(), None),
            Err(ListError::ForeignProfile)
        );
        // one of our derived profile IDs owned by someone else
        let cur = selected_list(json!([profile(&panel_prof_id(id, "px"), "ua")]));
        assert_eq!(
            build_panel_list(&cur, &me(), &panel_set(), None),
            Err(ListError::ForeignProfile)
        );
        let cur = selected_list(json!([]));
        let refused = |set: &[PanelProfile]| {
            matches!(
                build_panel_list(&cur, &me(), set, None),
                Err(ListError::InvalidProfile(_))
            )
        };
        assert!(refused(&[]), "no profiles");
        let foreign = [PanelProfile::new("p1", "A", 300, true, true)];
        assert!(refused(&foreign), "foreign id");
        let twice = [
            PanelProfile::new(id, "A", 300, true, true),
            PanelProfile::new(id, "B", 300, true, true),
        ];
        assert!(refused(&twice), "same id twice");
        assert!(
            refused(&[PanelProfile::new(id, " ", 300, true, true)]),
            "no name"
        );
        assert!(
            refused(&[PanelProfile::new(id, "A", 400, true, true)]),
            "dpi"
        );
    }

    #[test]
    fn build_list_keeps_panel_profiles_of_ours() {
        // pairing again after several profiles were written: the derived ones stay in place
        let derived = profile(&panel_prof_id(me().prof_id, "p1"), me().user_id);
        let cur = selected_list(json!([
            profile("p1", "ua"),
            profile(me().prof_id, me().user_id),
            derived.clone(),
        ]));
        let out = parse(&build_list(&cur, &me(), None).unwrap());
        let got = ids(&out["profiles"]);
        assert_eq!(got.len(), 3);
        assert_eq!(out["profiles"][1], derived);
        assert_eq!(got[2], me().prof_id);
    }

    #[test]
    fn panel_prof_id_is_stable_and_recognised() {
        let id = me().prof_id;
        let a = panel_prof_id(id, "p18c2f0a1b2c3d4e50");
        assert_eq!(a, panel_prof_id(id, "p18c2f0a1b2c3d4e50"));
        assert_eq!(a.len(), 32);
        assert!(
            a.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        assert!(a.starts_with(&id[..16]));
        assert_ne!(a, panel_prof_id(id, "p18c2f0a1b2c3d4e51"));
        assert_ne!(a, id);
        // the hash is fixed for all versions: FNV-1a 64 of "p1"
        assert_eq!(
            panel_prof_id(id, "p1"),
            format!("{}08d59707b575eaba", &id[..16])
        );
        assert!(is_own_prof_id(id, id));
        assert!(is_own_prof_id(id, &a));
        assert!(is_own_prof_id(id, &a.to_ascii_uppercase()));
        assert!(!is_own_prof_id(id, "p1"));
        assert!(!is_own_prof_id(id, &format!("0{}", &a[1..])));
        // identities that are not 32 hex digits (tests) still give 32 hex digits
        let t = panel_prof_id("prof-1", "p1");
        assert_eq!(t.len(), 32);
        assert!(is_own_prof_id("prof-1", &t));
        assert!(is_own_prof_id("prof-1", "prof-1"));
    }

    #[test]
    fn resolution_names_both_ways() {
        for (dpi, name) in [
            (150, "normal"),
            (200, "fine"),
            (300, "superfine"),
            (600, "excellent"),
        ] {
            assert_eq!(resolution_name(dpi), Some(name));
            assert_eq!(resolution_dpi(name), Some(dpi));
        }
        assert_eq!(resolution_name(400), None);
        assert_eq!(resolution_dpi("auto"), None);
    }

    #[test]
    fn selected_profile_parsed_from_the_0200_reply() {
        let reply = json!({"profiles":[{"prof_id":"abc","prof_name":"Grau","user_id":"u1",
            "scan_info":[{"resolution":"fine","color_mode":"gray","paper_handling":"single"}]}],
            "version":1});
        let p = parse_selected_profile(&reply).unwrap().unwrap();
        assert_eq!(
            p,
            SelectedProfile {
                prof_id: "abc".into(),
                name: "Grau".into(),
                user_id: Some("u1".into()),
                dpi: Some(200),
                color: Some(false),
                duplex: Some(false),
            }
        );
        let auto = json!({"profiles":[{"prof_id":"x","scan_info":[{"resolution":"auto",
            "color_mode":"auto"}]}]});
        let p = parse_selected_profile(&auto).unwrap().unwrap();
        assert_eq!((p.dpi, p.color, p.duplex), (None, None, None));
        assert_eq!(p.name, "");
        assert_eq!(parse_selected_profile(&json!({"profiles":[]})), Ok(None));
        assert_eq!(
            parse_selected_profile(&json!({"version":1})),
            Err(ListError::MissingProfiles)
        );
        assert_eq!(
            parse_selected_profile(&json!({"profiles":[{"prof_name":"x"}]})),
            Err(ListError::MissingProfiles)
        );
    }

    fn nas() -> NetworkFolder {
        NetworkFolder {
            server: "192.0.2.10".into(),
            path: "/scans/post".into(),
            user: "scanner".into(),
            password: "secret".into(),
            drop_blank: true,
            turn: true,
        }
    }

    fn with_folder(key: &str) -> PanelProfile {
        PanelProfile {
            folder: Some(nas()),
            ..PanelProfile::new(&panel_prof_id(me().prof_id, key), "NAS", 200, false, true)
        }
    }

    #[test]
    fn a_network_folder_stands_next_to_ordinary_profiles() {
        let main = PanelProfile::new(me().prof_id, "Dokument", 300, true, true);
        let mut cur = list(ME);
        cur["profiles"] = json!([]);
        let set = [main.clone(), with_folder("a")];
        let out = parse(&build_panel_list(&cur, &me(), &set, None).unwrap());
        let (plain, nas_entry) = (&out["profiles"][0], &out["profiles"][1]);
        assert_eq!(plain["prof_type"], 0);
        assert!(plain.get("network_folder_info").is_none());
        assert_eq!(nas_entry["prof_type"], 3);
        let info = &nas_entry["network_folder_info"];
        assert_eq!(info["server_host"], "192.0.2.10");
        assert_eq!(info["ip_address"], "192.0.2.10");
        assert_eq!(info["folder_path"], "/scans/post");
        assert_eq!(info["host_id"], ME);
        assert_eq!(info["isRequestAuth"], 1, "a number, not true");
        let scan = &nas_entry["scan_info"][0];
        assert_eq!(scan["resolution"], "fine");
        assert_eq!(scan["color_mode"], "gray");
        assert_eq!(
            (&scan["file_format"], &scan["rotate"]),
            (&json!(2), &json!(4))
        );
        assert!(!out.to_string().contains("secret"));

        // written again as an ordinary profile, nothing of the folder stays
        let plain_again = PanelProfile {
            folder: None,
            ..with_folder("a")
        };
        let again = parse(&build_panel_list(&out, &me(), &[main, plain_again], None).unwrap());
        assert_eq!(again["profiles"][1]["prof_type"], 0);
        assert!(!again.to_string().contains("network_folder_info"));
    }

    #[test]
    fn the_main_profile_never_becomes_a_network_folder() {
        let p = PanelProfile {
            prof_id: me().prof_id.into(),
            ..with_folder("a")
        };
        assert!(matches!(
            build_panel_list(&list(ME), &me(), &[p], None),
            Err(ListError::InvalidProfile(_))
        ));
    }

    #[test]
    fn the_scanners_own_way_to_show_a_folder_still_matches() {
        let set = [with_folder("a")];
        let mut out = parse(&build_panel_list(&list(ME), &me(), &set, None).unwrap());
        let last = out["profiles"].as_array().unwrap().len() - 1;
        let p = &mut out["profiles"][last];
        p["network_folder_info"]["ip_address"] = json!("");
        p["network_folder_info"]["isRequestAuth"] = json!(0);
        assert!(nas().is_in(p));
        for other in [
            NetworkFolder {
                password: "new".into(),
                ..nas()
            },
            NetworkFolder {
                path: "/scans".into(),
                ..nas()
            },
            NetworkFolder {
                turn: false,
                ..nas()
            },
        ] {
            assert!(!other.is_in(p));
        }
    }

    #[test]
    fn a_backup_holds_no_account_of_ours() {
        let mut cur =
            parse(&build_panel_list(&list(ME), &me(), &[with_folder("a")], None).unwrap());
        let mut foreign = cur["profiles"].as_array().unwrap().last().unwrap().clone();
        foreign["prof_id"] = json!("0000000000000000aaaaaaaaaaaaaaaa");
        cur["profiles"]
            .as_array_mut()
            .unwrap()
            .insert(0, foreign.clone());
        let text = cur.to_string();
        let kept = parse(&backup_text(&text, &cur, me().prof_id));
        assert_eq!(kept["profiles"][0], foreign);
        let ours = kept["profiles"].as_array().unwrap().last().unwrap();
        assert_eq!(ours["network_folder_info"]["password"], "");
        assert_eq!(ours["network_folder_info"]["folder_path"], "/scans/post");
        let plain = list(ME);
        assert_eq!(backup_text("as read", &plain, me().prof_id), "as read");
    }
}
