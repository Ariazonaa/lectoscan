//! A profile as the web interface shows and changes it: the values most people set. Everything
//! else a profile has (metadata, what happens after saving and so on) stays as it is.

use std::path::{Component, Path, PathBuf};

use lectoscan_app::after_save::AfterSave;
use lectoscan_app::i18n::{t, tf};
use lectoscan_app::profiles::{ColorMode, Format, MAX_SPLIT_PAGES, Profile, SaveTarget, Split};
use lectoscan_app::settings::Settings;
use lectoscan_app::{s3, webdav};
use serde::{Deserialize, Serialize};

const MAX_TEXT: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Form {
    /// Empty for a new profile.
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub dpi: u16,
    pub color: ColorMode,
    pub duplex: bool,
    pub format: Format,
    /// The folder below the scans folder; `None` when the profile saves somewhere else, which
    /// only the settings file can change.
    pub folder: Option<String>,
    pub pattern: String,
    pub ocr: bool,
    pub drop_blank: bool,
    pub auto_rotate: bool,
    pub clean: bool,
    /// How a stack becomes documents, and the pages of each with [`Split::Pages`]; missing: as
    /// before.
    #[serde(default)]
    pub split: Option<Split>,
    #[serde(default)]
    pub split_pages: Option<u16>,
    /// Where it saves; missing: as before.
    #[serde(default)]
    pub to: Option<Targets>,
}

/// Where a profile saves, with the values of each place also while it is off.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Targets {
    /// Its folder, and further ones the desktop app gave it.
    pub folder: bool,
    pub paperless: bool,
    pub paperless_url: String,
    pub paperless_correspondent: String,
    pub paperless_document_type: String,
    pub paperless_tags: Vec<String>,
    pub webdav: bool,
    pub webdav_url: String,
    pub webdav_user: String,
    pub webdav_folder: String,
    pub s3: bool,
    pub s3_place: s3::Place,
}

impl Targets {
    fn of(p: &Profile) -> Targets {
        // settings of an older version have no list yet
        let mut p = p.clone();
        p.fix_targets();
        Targets {
            folder: p.targets.iter().any(|t| t.path().is_some()),
            // kept for a JPEG profile, which sends nothing there
            paperless: p.targets.contains(&SaveTarget::Paperless),
            paperless_url: p.paperless_url.clone(),
            paperless_correspondent: p.paperless_correspondent.clone(),
            paperless_document_type: p.paperless_document_type.clone(),
            paperless_tags: p.paperless_tags.clone(),
            webdav: p.sends_to_webdav(),
            webdav_url: p.webdav_url.clone(),
            webdav_user: p.webdav_user.clone(),
            webdav_folder: p.webdav_folder.clone(),
            s3: p.sends_to_s3(),
            s3_place: p.s3.clone(),
        }
    }

    /// Puts the values into `p`; the core checks them when it stores the profile.
    fn put(&self, p: &mut Profile) -> Result<(), String> {
        let texts = [
            &self.paperless_url,
            &self.paperless_correspondent,
            &self.paperless_document_type,
            &self.webdav_url,
            &self.webdav_user,
            &self.webdav_folder,
            &self.s3_place.url,
            &self.s3_place.region,
            &self.s3_place.bucket,
            &self.s3_place.folder,
            &self.s3_place.key_id,
        ];
        let tags = &self.paperless_tags;
        if tags.len() > 50 || texts.into_iter().chain(tags).any(|s| unusable(s)) {
            return Err(t("web.text_invalid"));
        }
        p.paperless_url.clone_from(&self.paperless_url);
        p.paperless_correspondent
            .clone_from(&self.paperless_correspondent);
        p.paperless_document_type
            .clone_from(&self.paperless_document_type);
        p.paperless_tags.clone_from(tags);
        p.webdav_url.clone_from(&self.webdav_url);
        p.webdav_user.clone_from(&self.webdav_user);
        p.webdav_folder.clone_from(&self.webdav_folder);
        p.s3 = self.s3_place.clone();
        // the list follows the folder just chosen
        p.fix_targets();
        let mut list = p.targets.clone();
        for (target, on) in [
            (SaveTarget::Paperless, self.paperless),
            (SaveTarget::Webdav, self.webdav),
            (SaveTarget::S3, self.s3),
        ] {
            if !on {
                list.retain(|t| *t != target);
            } else if !list.contains(&target) {
                list.push(target);
            }
        }
        if !self.folder {
            list.retain(|t| t.path().is_none());
        } else if list.iter().all(|t| t.path().is_none()) {
            list.insert(0, SaveTarget::folder(p.folder.clone()));
        }
        if list.is_empty() {
            return Err(t("profiles.targets_none"));
        }
        p.set_targets(list);
        Ok(())
    }
}

/// The secrets typed with a profile; empty: as before.
#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Secrets {
    pub paperless_token: String,
    pub webdav_password: String,
    pub s3_secret: String,
}

/// Whether two addresses are the same server: a stored secret goes to no other one.
pub fn same_server(a: &str, b: &str) -> bool {
    match (webdav::base_url(a), webdav::base_url(b)) {
        (Ok(a), Ok(b)) => a.origin() == b.origin(),
        _ => false,
    }
}

fn unusable(s: &str) -> bool {
    s.chars().count() > MAX_TEXT || s.chars().any(char::is_control)
}

/// What the list shows besides the form.
#[derive(Debug, Clone, Serialize)]
pub struct View {
    #[serde(flatten)]
    pub form: Form,
    pub automatic: bool,
    pub active: bool,
    /// The folder in full.
    pub path: String,
    /// Which secrets are stored (never the secrets).
    pub has: Has,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct Has {
    pub paperless: bool,
    pub webdav: bool,
    pub s3: bool,
}

/// `folder` as written below `root`, with `/`; `None` outside of it.
fn below(root: &Path, folder: &Path) -> Option<String> {
    let rest = folder.strip_prefix(root).ok()?;
    let parts: Vec<_> = rest
        .components()
        .map(|c| match c {
            Component::Normal(n) => n.to_str(),
            _ => None,
        })
        .collect::<Option<_>>()?;
    Some(parts.join("/"))
}

/// The folder `text` names below `root`; never one outside.
pub fn folder_in(root: &Path, text: &str) -> Result<PathBuf, String> {
    let bad = || t("web.folder_invalid");
    let text = text.trim();
    if text.chars().count() > MAX_TEXT {
        return Err(bad());
    }
    let mut out = root.to_path_buf();
    for part in text.split('/').map(str::trim).filter(|p| !p.is_empty()) {
        let ok = !part.chars().any(|c| c.is_control() || r#"\:*?"<>|"#.contains(c))
            // also "..", and what Windows and network drives cannot store
            && !part.ends_with('.');
        if !ok {
            return Err(bad());
        }
        out.push(part);
    }
    Ok(out)
}

pub fn view(p: &Profile, root: &Path, active: bool, has: Has) -> View {
    View {
        form: Form {
            id: p.id.clone(),
            name: p.name.clone(),
            dpi: p.dpi,
            color: p.color,
            duplex: p.duplex,
            format: p.format,
            folder: below(root, &p.folder),
            pattern: p.name_pattern.clone(),
            ocr: p.ocr,
            drop_blank: p.drop_blank,
            auto_rotate: p.auto_rotate,
            clean: p.cleans_background(),
            split: Some(p.split),
            split_pages: Some(p.split_pages),
            to: Some(Targets::of(p)),
        },
        automatic: p.automatic,
        active,
        path: p.folder.display().to_string(),
        has,
    }
}

/// The profile `form` stands for: `old` with its values, or a new one.
pub fn apply(form: &Form, old: Option<&Profile>, root: &Path) -> Result<Profile, String> {
    let mut p = match old {
        Some(p) => p.clone(),
        None => {
            let s = Settings {
                folder: root.to_path_buf(),
                ..Settings::default()
            };
            Profile::from_settings(&s, "")
        }
    };
    if unusable(&form.name) || unusable(&form.pattern) {
        return Err(t("web.text_invalid"));
    }
    p.name = form.name.trim().to_owned();
    // programs to open the files with belong to the desktop app
    if p.after_save == AfterSave::OpenWith {
        p.after_save = AfterSave::Nothing;
    }
    if p.automatic {
        // it scans with fixed values and saves with the others
        return Ok(p);
    }
    if ![150, 200, 300, 600].contains(&form.dpi) {
        return Err(t("web.text_invalid"));
    }
    p.dpi = form.dpi;
    p.color = form.color;
    p.duplex = form.duplex;
    p.format = form.format;
    p.name_pattern = form.pattern.trim().to_owned();
    p.ocr = form.ocr;
    p.drop_blank = form.drop_blank;
    p.auto_rotate = form.auto_rotate;
    if form.clean != p.cleans_background() {
        p.clean_background = Some(form.clean);
    }
    if let Some(split) = form.split {
        p.split = split;
    }
    if let Some(n) = form.split_pages {
        if p.split == Split::Pages && !(1..=MAX_SPLIT_PAGES).contains(&n) {
            let max = MAX_SPLIT_PAGES.to_string();
            return Err(tf("profiles.split_pages_range", &[("max", &max)]));
        }
        p.split_pages = n;
    }
    if let Some(f) = &form.folder
        && (old.is_none() || below(root, &p.folder).is_some())
    {
        p.folder = folder_in(root, f)?;
    }
    if let Some(to) = &form.to {
        to.put(&mut p)?;
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        std::env::temp_dir().join("scans")
    }

    #[test]
    fn folders_stay_below_the_scans_folder() {
        let r = root();
        assert_eq!(folder_in(&r, "").unwrap(), r);
        assert_eq!(
            folder_in(&r, " Post/2026/ ").unwrap(),
            r.join("Post").join("2026")
        );
        // a leading slash means the scans folder, not the system's
        assert_eq!(folder_in(&r, "/etc").unwrap(), r.join("etc"));
        for bad in ["..", "a/../../b", ".", "a\\..\\b", "C:/x", "a\0b"] {
            assert!(folder_in(&r, bad).is_err(), "{bad:?}");
        }
        assert!(folder_in(&r, &"x".repeat(300)).is_err());
    }

    #[test]
    fn what_the_form_does_not_show_stays() {
        let r = root();
        let old = Profile {
            id: "p1".into(),
            name: "Post".into(),
            folder: r.join("Post"),
            split_pages: 7,
            sharpen_text: true,
            paperless_tags: vec!["scan".into()],
            ..Profile::default()
        };
        let mut form = view(&old, &r, false, Has::default()).form;
        let mut old = old;
        old.fix_targets();
        assert_eq!(form.folder.as_deref(), Some("Post"));
        assert_eq!(apply(&form, Some(&old), &r).unwrap(), old);
        form.name = " Briefe ".into();
        form.folder = Some("Briefe/2026".into());
        form.dpi = 200;
        let new = apply(&form, Some(&old), &r).unwrap();
        assert_eq!((new.name.as_str(), new.dpi), ("Briefe", 200));
        assert_eq!(new.folder, r.join("Briefe").join("2026"));
        assert_eq!((new.split_pages, new.sharpen_text), (7, true));
        // splitting: as chosen, as before when the form does not say
        form.split = Some(Split::Content);
        assert_eq!(apply(&form, Some(&old), &r).unwrap().split, Split::Content);
        (form.split, form.split_pages) = (Some(Split::Pages), Some(0));
        assert!(apply(&form, Some(&old), &r).is_err());
        (form.split, form.split_pages) = (None, None);
        assert_eq!(apply(&form, Some(&old), &r).unwrap().split, old.split);
        form.dpi = 299;
        assert!(apply(&form, Some(&old), &r).is_err());
    }

    #[test]
    fn targets_are_added_and_taken_away() {
        let r = root();
        let far = std::env::temp_dir().join("far");
        let mut old = Profile {
            id: "p1".into(),
            name: "Post".into(),
            folder: r.join("Post"),
            ..Profile::default()
        };
        old.set_targets(vec![
            SaveTarget::folder(r.join("Post")),
            SaveTarget::folder(far.clone()),
        ]);
        let mut form = view(&old, &r, false, Has::default()).form;
        assert_eq!(apply(&form, Some(&old), &r).unwrap(), old);
        let to = form.to.as_mut().unwrap();
        (to.paperless, to.s3) = (true, true);
        to.paperless_url = "paperless.example".into();
        form.folder = Some("Neu".into());
        let new = apply(&form, Some(&old), &r).unwrap();
        assert_eq!(
            new.targets,
            [
                SaveTarget::folder(r.join("Neu")),
                SaveTarget::folder(far),
                SaveTarget::Paperless,
                SaveTarget::S3
            ]
        );
        let to = form.to.as_mut().unwrap();
        (to.folder, to.paperless) = (false, false);
        let only = apply(&form, Some(&new), &r).unwrap();
        assert_eq!(only.targets, [SaveTarget::S3]);
        assert_eq!(only.folder, r.join("Neu"), "for a failed upload");
        form.to.as_mut().unwrap().s3 = false;
        assert!(apply(&form, Some(&only), &r).is_err(), "no target left");
        form.to.as_mut().unwrap().folder = true;
        let back = apply(&form, Some(&only), &r).unwrap();
        assert_eq!(back.targets, [SaveTarget::folder(r.join("Neu"))]);
        form.to = None;
        assert_eq!(apply(&form, Some(&only), &r).unwrap().targets, only.targets);
    }

    #[test]
    fn a_stored_secret_stays_with_its_server() {
        assert!(same_server("nas.example/a", "https://nas.example/b"));
        for other in [
            "http://nas.example",
            "https://nas.example:444",
            "x.example",
            "",
        ] {
            assert!(!same_server("https://nas.example", other), "{other}");
        }
    }

    #[test]
    fn a_folder_elsewhere_is_shown_but_not_moved() {
        let r = root();
        let elsewhere = std::env::temp_dir().join("other");
        let old = Profile {
            folder: elsewhere.clone(),
            ..Profile::default()
        };
        let mut form = view(&old, &r, false, Has::default()).form;
        assert_eq!(form.folder, None);
        form.folder = Some("Post".into());
        assert_eq!(apply(&form, Some(&old), &r).unwrap().folder, elsewhere);
    }
}
