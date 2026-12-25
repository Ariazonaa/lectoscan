//! A profile as the web interface shows and changes it: the values most people set. Everything
//! else a profile has (Paperless-ngx, WebDAV, S3, splitting and so on) stays as it is.

use std::path::{Component, Path, PathBuf};

use lectoscan_app::after_save::AfterSave;
use lectoscan_app::i18n::t;
use lectoscan_app::profiles::{ColorMode, Format, Profile};
use lectoscan_app::settings::Settings;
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

pub fn view(p: &Profile, root: &Path, active: bool) -> View {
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
        },
        automatic: p.automatic,
        active,
        path: p.folder.display().to_string(),
        paperless: p.sends_to_paperless(),
        webdav: p.sends_to_webdav(),
        s3: p.sends_to_s3(),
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
    let long = |s: &str| s.chars().count() > MAX_TEXT || s.chars().any(char::is_control);
    if long(&form.name) || long(&form.pattern) {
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
    if let Some(f) = &form.folder
        && (old.is_none() || below(root, &p.folder).is_some())
    {
        p.folder = folder_in(root, f)?;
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
        let mut form = view(&old, &r, false).form;
        assert_eq!(form.folder.as_deref(), Some("Post"));
        assert_eq!(apply(&form, Some(&old), &r).unwrap(), old);
        form.name = " Briefe ".into();
        form.folder = Some("Briefe/2026".into());
        form.dpi = 200;
        let new = apply(&form, Some(&old), &r).unwrap();
        assert_eq!((new.name.as_str(), new.dpi), ("Briefe", 200));
        assert_eq!(new.folder, r.join("Briefe").join("2026"));
        assert_eq!((new.split_pages, new.sharpen_text), (7, true));
        form.dpi = 299;
        assert!(apply(&form, Some(&old), &r).is_err());
    }

    #[test]
    fn a_folder_elsewhere_is_shown_but_not_moved() {
        let r = root();
        let elsewhere = std::env::temp_dir().join("other");
        let old = Profile {
            folder: elsewhere.clone(),
            ..Profile::default()
        };
        let mut form = view(&old, &r, false).form;
        assert_eq!(form.folder, None);
        form.folder = Some("Post".into());
        assert_eq!(apply(&form, Some(&old), &r).unwrap().folder, elsewhere);
    }
}
