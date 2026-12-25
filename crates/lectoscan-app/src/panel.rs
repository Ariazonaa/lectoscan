//! The app's profiles on the scanner's touch panel: their stable panel IDs, the set to write and
//! whether the panel already shows it.
//!
//! Every profile gets a panel ID once (see [`assign_ids`]): the identity's own profile ID for one
//! of them, which PC scans select (0x0610), and for the others one derived from the profile's id
//! (see [`lectoscan_proto::users::panel_prof_id`]). Renaming and reordering never change an ID.

use lectoscan_proto::users::{
    NAME, PanelProfile, is_own_prof_id, panel_prof_id, resolution_dpi, selected_host,
};
use serde_json::Value;

use crate::profiles::{Profile, usable_panel_icon};
use crate::settings::Settings;

/// Gives every profile a panel ID, keeping the ones it has. One profile always carries the
/// identity's own profile ID `identity_prof_id`: the first one when the IDs are given out for the
/// first time, and again the first one when the profile that carried it was deleted (so PC scans
/// keep selecting a profile the panel has). IDs that are not Lectoscan's for this identity (a backup
/// of another PC) or that are taken by an earlier profile are given out again. Returns whether
/// anything changed.
pub fn assign_ids(profiles: &mut [Profile], identity_prof_id: &str) -> bool {
    let before: Vec<String> = profiles.iter().map(|p| p.panel_id.clone()).collect();
    for i in 0..profiles.len() {
        let id = &profiles[i].panel_id;
        let usable = !id.is_empty()
            && is_own_prof_id(identity_prof_id, id)
            && !profiles[..i].iter().any(|q| q.panel_id == *id);
        if !usable {
            profiles[i].panel_id.clear();
        }
    }
    if !profiles.iter().any(|p| p.panel_id == identity_prof_id)
        && let Some(first) = profiles.first_mut()
    {
        first.panel_id = identity_prof_id.to_owned();
    }
    for i in 0..profiles.len() {
        if profiles[i].panel_id.is_empty() {
            let derived = panel_prof_id(identity_prof_id, &profiles[i].id);
            // a second profile with the same app id (never written by Lectoscan): leave it off
            if !profiles.iter().any(|q| q.panel_id == derived) {
                profiles[i].panel_id = derived;
            }
        }
    }
    profiles.iter().map(|p| &p.panel_id).ne(before.iter())
}

/// The profiles to write to the panel, in the app's order. With the panel switch off only the
/// single profile "Lectoscan" with the identity's profile ID, as before there were several.
/// Profiles without a panel ID (see [`assign_ids`]) are left out; never empty.
pub fn wanted(s: &Settings, identity_prof_id: &str) -> Vec<PanelProfile> {
    let single = || vec![PanelProfile::new(identity_prof_id, NAME, 300, true, true)];
    if !s.panel_profiles {
        return single();
    }
    let set: Vec<PanelProfile> = s
        .profiles
        .iter()
        .filter(|p| !p.panel_id.is_empty())
        .map(|p| PanelProfile {
            icon_id: u32::from(usable_panel_icon(p.panel_icon)),
            ..PanelProfile::new(
                &p.panel_id,
                panel_name(&p.name),
                p.dpi,
                // the scanner scans colour for the automatic and black and white modes too
                p.color.is_colour(),
                p.duplex,
            )
        })
        .collect();
    if set.is_empty() { single() } else { set }
}

/// The name as the panel gets it: without surrounding spaces, never empty.
fn panel_name(name: &str) -> &str {
    match name.trim() {
        "" => NAME,
        n => n,
    }
}

/// Whether the user list `list` (as 0x0100 returns it) selects the host `host_hex`.
pub fn selected(list: &Value, host_hex: &str) -> bool {
    selected_host(list).is_some_and(|h| h.eq_ignore_ascii_case(host_hex))
}

/// Whether `list` (as 0x0100 returns it) holds exactly `wanted` as Lectoscan's profiles: the same
/// IDs in the same order (by `disp_order`), and with `values` also the same names, icons,
/// resolution, colour and sides. Profiles that are not Lectoscan's do not count.
pub fn shows(list: &Value, wanted: &[PanelProfile], identity_prof_id: &str, values: bool) -> bool {
    let Some(all) = list.get("profiles").and_then(Value::as_array) else {
        return false;
    };
    let mut ours: Vec<&Value> = all
        .iter()
        .filter(|p| {
            p.get("prof_id")
                .and_then(Value::as_str)
                .is_some_and(|id| is_own_prof_id(identity_prof_id, id))
        })
        .collect();
    // stable: entries without an order keep their place among equals
    ours.sort_by_key(|p| p.get("disp_order").and_then(Value::as_i64).unwrap_or(0));
    ours.len() == wanted.len()
        && ours
            .iter()
            .zip(wanted)
            .all(|(have, want)| same(have, want, values))
}

fn same(have: &Value, want: &PanelProfile, values: bool) -> bool {
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    if text(have, "prof_id").as_deref() != Some(want.prof_id.as_str()) {
        return false;
    }
    if have["prof_type"].as_i64().unwrap_or(0) != if want.folder.is_some() { 3 } else { 0 }
        || want.folder.as_ref().is_some_and(|f| !f.is_in(have))
    {
        return false;
    }
    if !values && want.folder.is_none() {
        return true;
    }
    let info = have.get("scan_info").and_then(|s| s.get(0));
    let field = |k: &str| info.and_then(|i| i.get(k)).and_then(Value::as_str);
    text(have, "prof_name").as_deref() == Some(want.name.as_str())
        && have.get("icon_id").and_then(Value::as_u64) == Some(u64::from(want.icon_id))
        && field("resolution").and_then(resolution_dpi) == Some(want.dpi)
        && field("color_mode") == Some(if want.color { "color" } else { "gray" })
        && field("paper_handling") == Some(if want.duplex { "both" } else { "single" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::ColorMode;
    use serde_json::json;

    const IDENT: &str = "99998888777766665555444433332222";

    fn profile(id: &str, name: &str) -> Profile {
        Profile {
            id: id.into(),
            name: name.into(),
            ..Profile::default()
        }
    }

    fn three() -> Vec<Profile> {
        vec![profile("pa", "A"), profile("pb", "B"), profile("pc", "C")]
    }

    #[test]
    fn the_first_profile_gets_the_identity_and_the_others_derived_ids() {
        let mut list = three();
        assert!(assign_ids(&mut list, IDENT));
        assert_eq!(list[0].panel_id, IDENT);
        assert_eq!(list[1].panel_id, panel_prof_id(IDENT, "pb"));
        assert_eq!(list[2].panel_id, panel_prof_id(IDENT, "pc"));
        // a second call changes nothing
        let again = list.clone();
        assert!(!assign_ids(&mut list, IDENT));
        assert_eq!(list, again);
    }

    #[test]
    fn reordering_renaming_and_adding_keep_the_ids() {
        let mut list = three();
        assign_ids(&mut list, IDENT);
        let ids: Vec<String> = list.iter().map(|p| p.panel_id.clone()).collect();
        list.swap(0, 2);
        list[1].name = "Neu".into();
        list.push(profile("pd", "D"));
        assert!(assign_ids(&mut list, IDENT));
        assert_eq!(list[0].panel_id, ids[2]);
        assert_eq!(list[1].panel_id, ids[1]);
        assert_eq!(
            list[2].panel_id, ids[0],
            "the identity's ID moved with its profile"
        );
        assert_eq!(list[3].panel_id, panel_prof_id(IDENT, "pd"));
    }

    #[test]
    fn deleting_the_identitys_profile_hands_its_id_to_the_first() {
        let mut list = three();
        assign_ids(&mut list, IDENT);
        list.remove(0);
        assert!(assign_ids(&mut list, IDENT));
        assert_eq!(list[0].panel_id, IDENT);
        assert_eq!(list[1].panel_id, panel_prof_id(IDENT, "pc"));
    }

    #[test]
    fn foreign_and_duplicate_ids_are_given_out_again() {
        let mut list = three();
        list[0].panel_id = "00001111222233334444555566667777".into(); // another identity's
        list[1].panel_id = IDENT.into();
        list[2].panel_id = IDENT.into(); // copied profile
        assert!(assign_ids(&mut list, IDENT));
        assert_eq!(list[0].panel_id, panel_prof_id(IDENT, "pa"));
        assert_eq!(list[1].panel_id, IDENT);
        assert_eq!(list[2].panel_id, panel_prof_id(IDENT, "pc"));
    }

    fn settings() -> Settings {
        let mut s = Settings {
            profiles: three(),
            ..Settings::default()
        };
        s.profiles[1].color = ColorMode::Gray;
        s.profiles[1].dpi = 200;
        s.profiles[2].duplex = false;
        s.profiles[2].name = "  C  ".into();
        s.profiles[2].panel_icon = 24;
        assign_ids(&mut s.profiles, IDENT);
        s
    }

    #[test]
    fn the_wanted_set_follows_the_profiles_or_is_the_single_one() {
        let s = settings();
        let w = wanted(&s, IDENT);
        assert_eq!(w.len(), 3);
        assert_eq!(w[0].prof_id, IDENT);
        assert_eq!(
            (w[1].name.as_str(), w[1].dpi, w[1].color),
            ("B", 200, false)
        );
        assert_eq!((w[2].name.as_str(), w[2].duplex), ("C", false));
        let icons: Vec<u32> = w.iter().map(|p| p.icon_id).collect();
        assert_eq!(icons, [7, 7, 24]);
        assert!(
            w.iter().all(|p| p.color_id == 2),
            "the colour stays as it was"
        );
        let off = Settings {
            panel_profiles: false,
            ..s
        };
        let w = wanted(&off, IDENT);
        assert_eq!(w, [PanelProfile::new(IDENT, NAME, 300, true, true)]);
    }

    #[test]
    fn automatic_and_black_and_white_profiles_scan_colour_on_the_panel() {
        let mut s = settings();
        s.profiles[0].color = ColorMode::Auto;
        s.profiles[2].color = ColorMode::BlackWhite;
        let colours: Vec<bool> = wanted(&s, IDENT).iter().map(|p| p.color).collect();
        assert_eq!(colours, [true, false, true]);
    }

    #[test]
    fn an_icon_outside_1_to_30_goes_to_the_panel_as_the_document_icon() {
        let mut s = settings();
        s.profiles[0].panel_icon = 0;
        s.profiles[1].panel_icon = 31;
        s.profiles[2].panel_icon = 30;
        let icons: Vec<u32> = wanted(&s, IDENT).iter().map(|p| p.icon_id).collect();
        assert_eq!(icons, [7, 7, 30]);
    }

    fn entry(p: &PanelProfile, order: i64) -> Value {
        json!({"prof_id": p.prof_id, "prof_name": p.name, "user_id": "u", "disp_order": order,
            "icon_id": p.icon_id, "color_id": p.color_id,
            "scan_info": [{"resolution": lectoscan_proto::users::resolution_name(p.dpi),
                "color_mode": if p.color { "color" } else { "gray" },
                "paper_handling": if p.duplex { "both" } else { "single" }}]})
    }

    #[test]
    fn the_panel_shows_the_set_only_with_the_same_ids_order_and_values() {
        let w = wanted(&settings(), IDENT);
        let foreign = json!({"prof_id": "p1", "prof_name": "X", "disp_order": 1});
        let list = |profiles: Vec<Value>| json!({"profiles": profiles});
        let good = list(vec![
            foreign.clone(),
            entry(&w[1], 3),
            entry(&w[0], 2),
            entry(&w[2], 4),
        ]);
        assert!(shows(&good, &w, IDENT, true), "sorted by disp_order");
        // another order
        let swapped = list(vec![entry(&w[1], 2), entry(&w[0], 3), entry(&w[2], 4)]);
        assert!(!shows(&swapped, &w, IDENT, true));
        // one missing, one too many
        assert!(!shows(&list(vec![entry(&w[0], 1)]), &w, IDENT, true));
        // another name or value
        let mut renamed = w.clone();
        renamed[1].name = "Neu".into();
        assert!(!shows(&good, &renamed, IDENT, true));
        assert!(shows(&good, &renamed, IDENT, false), "ids only");
        let mut gray = w.clone();
        gray[0].color = false;
        assert!(!shows(&good, &gray, IDENT, true));
        // another icon: the panel has to be written again
        let mut icon = w.clone();
        icon[2].icon_id = 12;
        assert!(!shows(&good, &icon, IDENT, true));
        assert!(shows(&good, &icon, IDENT, false), "ids only");
        // no profiles at all
        assert!(!shows(&json!({}), &w, IDENT, true));
    }

    #[test]
    fn selection_is_compared_without_case() {
        let list = json!({"conn_user": {"select": {"id": "AABBCCDDEEFF0011"}}});
        assert!(selected(&list, "aabbccddeeff0011"));
        assert!(!selected(&list, "1122334455667788"));
        assert!(!selected(&json!({}), "1122334455667788"));
    }
}
