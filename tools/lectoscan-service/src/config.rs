//! The service's configuration: the app folder (`settings.json`, `identity.json`) and the secrets
//! (Paperless-ngx tokens, PDF passwords, the API token, the MQTT password) from `secrets.json` or
//! the environment.
//!
//! Everything here speaks plain English, like the command-line tool: the messages go to the
//! terminal or the journal of the person setting the service up.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lectoscan_app::core::default_names;
use lectoscan_app::i18n::{self, Lang};
use lectoscan_app::paperless;
use lectoscan_app::profiles::{Format, PdfProtection, Profile};
use lectoscan_app::secrets::{Kind, MemoryStore, SecretStore};
use lectoscan_app::settings::Settings;
use lectoscan_app::{s3, webdav};
use serde::Deserialize;

/// The settings file in the configuration folder (the desktop app's own format).
pub const SETTINGS: &str = "settings.json";
/// The identity file in the configuration folder (written by pairing).
pub const IDENTITY: &str = "identity.json";
/// The secrets file looked for in the configuration folder when none is given.
pub const SECRETS: &str = "secrets.json";
/// Environment variable with the Paperless-ngx API token for every profile that sends there.
pub const ENV_TOKEN: &str = "LECTOSCAN_PAPERLESS_TOKEN";
/// Environment variable with the password for every profile that saves PDFs with a password.
pub const ENV_PASSWORD: &str = "LECTOSCAN_PDF_PASSWORD";
/// Environment variable with the WebDAV password for every profile that uploads there.
pub const ENV_WEBDAV_PASSWORD: &str = "LECTOSCAN_WEBDAV_PASSWORD";
/// Environment variable with the S3 secret key for every profile that uploads there.
pub const ENV_S3_SECRET: &str = "LECTOSCAN_S3_SECRET";
/// Environment variable with the local API's token (wins over `api_token` in the secrets file).
pub const ENV_API_TOKEN: &str = "LECTOSCAN_API_TOKEN";
/// Environment variable with the MQTT broker's password (wins over `mqtt_password`).
pub const ENV_MQTT_PASSWORD: &str = "LECTOSCAN_MQTT_PASSWORD";
/// Environment variable with the Wi-Fi password of an iX500, iX100 or iX110 (wins over
/// `scanner_password`); without one the factory password is used.
pub const ENV_SCANNER_PASSWORD: &str = "LECTOSCAN_SCANNER_PASSWORD";

/// Checks that `settings.json` in `dir` exists and is a JSON object. The app reads the file value
/// by value and quietly keeps the default for what it cannot read; a service should rather not
/// start than scan into a default folder because of a typo.
pub fn check_settings_file(dir: &Path) -> Result<(), String> {
    let path = dir.join(SETTINGS);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!(
                "no {SETTINGS} in {}: take the settings of the desktop app with \
                 `lectoscan-service import <backup file>`, or write the file by hand (see the guide)",
                dir.display()
            ));
        }
        Err(e) => return Err(format!("{} cannot be read: {e}", path.display())),
    };
    match serde_json::from_str::<serde_json::Value>(&text) {
        Ok(serde_json::Value::Object(_)) => Ok(()),
        Ok(_) => Err(format!(
            "{} is not a settings file: it must hold a JSON object {{ ... }}",
            path.display()
        )),
        Err(e) => Err(format!("{} is not valid JSON: {e}", path.display())),
    }
}

/// Checks that the service is paired: `identity.json` in `dir`.
pub fn check_identity(dir: &Path) -> Result<(), String> {
    let path = dir.join(IDENTITY);
    if !path.exists() {
        return Err(format!(
            "not paired yet (no {IDENTITY} in {}): run `lectoscan-service pair`, or take the \
             desktop app's pairing with `lectoscan-service import --with-identity <backup file>`",
            dir.display()
        ));
    }
    lectoscan_net::Identity::load(&path)
        .map(|_| ())
        .map_err(|e| format!("{} cannot be used: {e}", path.display()))
}

/// Whether the service in `dir` is paired. Not being paired is an error unless it may scan over
/// USB (`usb`), which needs no pairing; a pairing that cannot be read always is.
pub fn paired(dir: &Path, usb: bool) -> Result<bool, String> {
    if usb && !dir.join(IDENTITY).exists() {
        return Ok(false);
    }
    check_identity(dir).map(|()| true)
}

/// The secrets of one profile in `secrets.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileSecrets {
    pub paperless_token: Option<String>,
    pub pdf_password: Option<String>,
    pub webdav_password: Option<String>,
    pub s3_secret: Option<String>,
}

/// `secrets.json`: values for every profile, and per profile (by name or id) values that win
/// over them.
///
/// ```json
/// {
///   "paperless_token": "...",
///   "pdf_password": "...",
///   "webdav_password": "...",
///   "s3_secret": "...",
///   "profiles": { "Invoices": { "paperless_token": "..." } }
/// }
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretsFile {
    pub paperless_token: Option<String>,
    pub pdf_password: Option<String>,
    pub webdav_password: Option<String>,
    pub s3_secret: Option<String>,
    #[serde(default)]
    pub profiles: BTreeMap<String, ProfileSecrets>,
    /// The token for the local API (written at the first start with the API on).
    pub api_token: Option<String>,
    /// The password for the MQTT broker.
    pub mqtt_password: Option<String>,
    /// The secret of the service that sends notifications (set on the web page).
    pub push_token: Option<String>,
    /// The Wi-Fi password of an iX500, iX100 or iX110, when it is not the factory one.
    pub scanner_password: Option<String>,
}

/// Secrets from the environment (see [`ENV_TOKEN`], [`ENV_PASSWORD`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvSecrets {
    pub paperless_token: Option<String>,
    pub pdf_password: Option<String>,
    pub webdav_password: Option<String>,
    pub s3_secret: Option<String>,
}

impl EnvSecrets {
    /// The values set in this process's environment.
    pub fn from_env() -> EnvSecrets {
        let var = |name: &str| std::env::var(name).ok();
        EnvSecrets {
            paperless_token: var(ENV_TOKEN),
            pdf_password: var(ENV_PASSWORD),
            webdav_password: var(ENV_WEBDAV_PASSWORD),
            s3_secret: var(ENV_S3_SECRET),
        }
    }
}

/// Reads the secrets file at `path`. A missing file is an error only when it was `required`
/// (given on the command line); then there are simply no secrets from a file. On Unix the file
/// must be readable by its owner only, like an SSH key.
pub fn read_secrets(path: &Path, required: bool) -> Result<SecretsFile, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !required => {
            return Ok(SecretsFile::default());
        }
        Err(e) => return Err(format!("secrets file {}: {e}", path.display())),
    };
    check_private(path)?;
    serde_json::from_str(&text)
        .map_err(|e| format!("secrets file {} cannot be read: {e}", path.display()))
}

/// The API token: from the environment, else from the secrets file; `None` when neither has
/// one. A token too short or with spaces is an error.
pub fn api_token(file: &SecretsFile) -> Result<Option<String>, String> {
    let env = std::env::var(ENV_API_TOKEN).ok();
    let Some(token) = given(env.as_ref()).or(given(file.api_token.as_ref())) else {
        return Ok(None);
    };
    if !lectoscan_automation::token_ok(token) {
        return Err(format!(
            "the API token must be at least 16 characters without spaces ({ENV_API_TOKEN} or \
             \"api_token\" in {SECRETS})"
        ));
    }
    Ok(Some(token.to_owned()))
}

/// The MQTT password: from the environment, else from the secrets file.
pub fn mqtt_password(file: &SecretsFile) -> Option<String> {
    let env = std::env::var(ENV_MQTT_PASSWORD).ok();
    given(env.as_ref())
        .or(given(file.mqtt_password.as_ref()))
        .map(str::to_owned)
}

/// The Wi-Fi password of an iX500, iX100 or iX110: the environment's, else the file's.
pub fn scanner_password(file: &SecretsFile) -> Option<String> {
    let env = std::env::var(ENV_SCANNER_PASSWORD).ok();
    given(env.as_ref())
        .or(given(file.scanner_password.as_ref()))
        .map(str::to_owned)
}

/// Puts `token` as `api_token` into the secrets file at `path` (made when missing, readable by
/// its owner only); everything else in it stays.
pub fn store_api_token(path: &Path, token: &str) -> Result<(), String> {
    change_secrets(path, |v| {
        v.insert("api_token".into(), token.into());
        true
    })
    .map_err(|e| {
        format!(
            "the API token cannot be stored: {e}; set {ENV_API_TOKEN} or put \"api_token\" into \
             the file yourself"
        )
    })
}

/// Puts the scanner's Wi-Fi password into the secrets file, as [`store_api_token`] does.
pub fn store_scanner_password(path: &Path, password: &str) -> Result<(), String> {
    change_secrets(path, |v| {
        v.insert("scanner_password".into(), password.into());
        true
    })
}

/// Secrets kept under a profile's `name` are kept under its `id` from now on, so a new name or
/// more secrets under the id do not hide them. When the name is `shared` with another profile, the
/// entry stays for that one too.
pub fn keep_profile_secrets(path: &Path, name: &str, id: &str, shared: bool) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    change_secrets(path, |v| {
        let Some(profiles) = v.get_mut("profiles").and_then(|p| p.as_object_mut()) else {
            return false;
        };
        if profiles.contains_key(id) {
            return false;
        }
        let own = if shared {
            profiles.get(name).cloned()
        } else {
            profiles.remove(name)
        };
        match own {
            Some(s) => profiles.insert(id.to_owned(), s).is_none(),
            None => false,
        }
    })
}

/// Fails when the secrets file could not be changed, before something is stored that needs it.
pub fn try_secrets(path: &Path) -> Result<(), String> {
    change_secrets(path, |_| true)
}

/// Keeps secrets of the profile `id` typed in the web interface, by their name in the file;
/// `None` removes one that is no longer used. An entry under the id hides one under the profile's
/// name: see [`keep_profile_secrets`].
pub fn store_profile_secrets(
    path: &Path,
    id: &str,
    values: &[(&str, Option<&str>)],
) -> Result<(), String> {
    if !path.exists() && values.iter().all(|(_, v)| v.is_none()) {
        return Ok(());
    }
    change_secrets(path, |all| {
        let profiles = all
            .entry("profiles")
            .or_insert_with(|| serde_json::json!({}));
        let Some(profiles) = profiles.as_object_mut() else {
            return false;
        };
        let own = profiles.entry(id).or_insert_with(|| serde_json::json!({}));
        let Some(own) = own.as_object_mut() else {
            return false;
        };
        let mut changed = false;
        for (key, value) in values {
            changed |= match value {
                Some(v) => own.insert((*key).into(), (*v).into()) != Some((*v).into()),
                None => own.remove(*key).is_some(),
            };
        }
        if own.is_empty() {
            profiles.remove(id);
        }
        changed
    })
}

/// Keeps the secret of the service that sends notifications; `None` removes it.
pub fn store_push_token(path: &Path, token: Option<&str>) -> Result<(), String> {
    if !path.exists() && token.is_none() {
        return Ok(());
    }
    change_secrets(path, |all| match token {
        Some(t) => all.insert("push_token".into(), t.into()) != Some(t.into()),
        None => all.remove("push_token").is_some(),
    })
}

/// Changes the secrets file at `path` (made when missing) when `f` says it changed something.
fn change_secrets(
    path: &Path,
    f: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>) -> bool,
) -> Result<(), String> {
    let mut v = match std::fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(serde_json::Value::Object(m)) => m,
            _ => return Err(format!("secrets file {} cannot be read", path.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(e) => return Err(format!("secrets file {}: {e}", path.display())),
    };
    if !f(&mut v) {
        return Ok(());
    }
    let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    write_private(path, &text).map_err(|e| format!("secrets file {}: {e}", path.display()))
}

/// The settings of a service nobody has set up yet: the first profiles, each with its own folder
/// below `scans`.
pub fn first_settings(scans: &Path, lang: Lang) -> Settings {
    let mut s = Settings {
        folder: scans.to_path_buf(),
        ..Settings::default()
    };
    s.ensure_profiles(default_names(lang).each_ref().map(String::as_str));
    s.ensure_automatic(&i18n::text(lang, "profile.automatic"));
    for p in &mut s.profiles {
        p.folder = if p.automatic {
            scans.to_path_buf()
        } else {
            scans.join(&p.name)
        };
        p.fix_targets();
    }
    let active = s.profile.clone();
    s.select(&active);
    s
}

/// Gives the profiles of [`first_settings`] nobody has changed the names of another language,
/// with their folders.
pub fn translate_first(s: &mut Settings, scans: &Path, from: Lang, to: Lang) {
    let (old, new) = (default_names(from), default_names(to));
    let automatic = |l| i18n::text(l, "profile.automatic");
    for p in &mut s.profiles {
        if p.automatic && p.name == automatic(from) {
            p.name = automatic(to);
        } else if let Some(i) = old.iter().position(|n| *n == p.name)
            && p.folder == scans.join(&old[i])
        {
            p.name = new[i].clone();
            p.folder = scans.join(&new[i]);
            p.fix_targets();
        }
    }
    let active = s.profile.clone();
    s.select(&active);
}

/// Writes `text` to `path` through a temporary file that only its owner may read.
pub(crate) fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("json.tmp");
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

/// Refuses a secrets file other users may read or change.
#[cfg(unix)]
fn check_private(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path)
        .map_err(|e| format!("secrets file {}: {e}", path.display()))?
        .permissions()
        .mode();
    if mode & 0o077 != 0 {
        return Err(format!(
            "secrets file {} is open to other users (mode {:03o}); allow its owner only: \
             chmod 600 {}",
            path.display(),
            mode & 0o777,
            path.display()
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_private(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// A non-empty value, trimmed.
fn given(v: Option<&String>) -> Option<&str> {
    v.map(|s| s.trim()).filter(|s| !s.is_empty())
}

/// The first value given: the profile's own, the environment's, the file's for all profiles.
fn pick<'a>(
    own: Option<&'a String>,
    env: Option<&'a String>,
    all: Option<&'a String>,
) -> Option<&'a str> {
    given(own).or(given(env)).or(given(all))
}

/// Whether profile `p` needs a secret of `kind`.
fn needs(p: &Profile, kind: Kind) -> bool {
    match kind {
        Kind::PaperlessToken => p.sends_to_paperless(),
        Kind::WebdavPassword => p.sends_to_webdav(),
        Kind::S3Secret => p.sends_to_s3(),
        Kind::PdfPassword => p.format == Format::Pdf && p.pdf_protection == PdfProtection::Password,
        // the automation's and the scanner's, not a profile's
        Kind::ApiToken
        | Kind::MqttPassword
        | Kind::PushToken
        | Kind::ScannerPassword
        | Kind::ScannerFolder => false,
    }
}

/// What [`fill_store`] did.
#[derive(Debug, Default)]
pub struct Filled {
    /// Every secret handed to the store, to keep them out of the log.
    pub values: Vec<String>,
    /// Profile entries in the secrets file that match no profile.
    pub unknown: Vec<String>,
}

/// Puts the secrets the profiles of `s` need into `store`, under each profile's id: the
/// profile's own entry in the file (by id, else by name) first, then the environment, then the
/// file's value for every profile.
pub fn fill_store(
    s: &Settings,
    file: &SecretsFile,
    env: &EnvSecrets,
    store: &dyn SecretStore,
) -> Result<Filled, String> {
    let mut out = Filled::default();
    for p in &s.profiles {
        let own = file
            .profiles
            .get(&p.id)
            .or_else(|| file.profiles.get(&p.name));
        for kind in [
            Kind::PaperlessToken,
            Kind::PdfPassword,
            Kind::WebdavPassword,
            Kind::S3Secret,
        ] {
            if !needs(p, kind) {
                continue;
            }
            let value = match kind {
                Kind::PaperlessToken => pick(
                    own.and_then(|o| o.paperless_token.as_ref()),
                    env.paperless_token.as_ref(),
                    file.paperless_token.as_ref(),
                ),
                Kind::PdfPassword => pick(
                    own.and_then(|o| o.pdf_password.as_ref()),
                    env.pdf_password.as_ref(),
                    file.pdf_password.as_ref(),
                ),
                Kind::WebdavPassword => pick(
                    own.and_then(|o| o.webdav_password.as_ref()),
                    env.webdav_password.as_ref(),
                    file.webdav_password.as_ref(),
                ),
                Kind::S3Secret => pick(
                    own.and_then(|o| o.s3_secret.as_ref()),
                    env.s3_secret.as_ref(),
                    file.s3_secret.as_ref(),
                ),
                Kind::ApiToken
                | Kind::MqttPassword
                | Kind::PushToken
                | Kind::ScannerPassword
                | Kind::ScannerFolder => None,
            };
            if let Some(v) = value {
                store.set(kind, &p.id, v)?;
                out.values.push(v.to_owned());
            }
        }
    }
    out.unknown = file
        .profiles
        .keys()
        .filter(|k| !s.profiles.iter().any(|p| p.id == **k || p.name == **k))
        .cloned()
        .collect();
    Ok(out)
}

/// What [`check_profiles`] found: errors stop the service, warnings are logged.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

/// The resolutions the scanner knows.
const DPIS: [u16; 4] = [150, 200, 300, 600];

/// Whether the profile saves to servers only: its folder takes just what they did not.
pub fn keeps_only_failures(p: &Profile) -> bool {
    let mut p = p.clone();
    p.fix_targets();
    p.target_folders().is_empty()
}

/// Checks every profile of `s` for what a service cannot ask about later: a resolution the
/// scanner knows, a full folder path on this system, a readable Paperless-ngx address, and the
/// secrets in `store`. Every profile counts, as any may be chosen on the panel.
pub fn check_profiles(s: &Settings, store: &dyn SecretStore) -> Report {
    let mut r = Report::default();
    let has = |kind: Kind, id: &str| store.get(kind, id).ok().flatten().is_some();
    for p in &s.profiles {
        let name = format!("profile \"{}\"", p.name);
        if !DPIS.contains(&p.dpi) {
            r.errors.push(format!(
                "{name}: {} dpi; the scanner knows 150, 200, 300 and 600",
                p.dpi
            ));
        }
        // the main folder (for PDFs sent to Paperless-ngx only: where they go when sending
        // fails), then the profile's other folders
        let mut folders: Vec<&Path> = vec![p.folder.as_path()];
        folders.extend(p.target_folders().into_iter().filter(|f| *f != p.folder));
        if p.automatic {
            // it saves each document as another profile says
            folders.clear();
        }
        for (i, folder) in folders.into_iter().enumerate() {
            if !folder.is_absolute() {
                r.errors.push(format!(
                    "{name}: the folder \"{}\" is no full path on this system; set \"{}\" in \
                     {SETTINGS}, or import again with --folder",
                    folder.display(),
                    if i == 0 { "folder" } else { "targets" }
                ));
            } else if !folder.is_dir()
                // without a folder among the targets it is made only when sending fails
                && !(i == 0 && keeps_only_failures(p))
            {
                r.warnings.push(format!(
                    "{name}: the folder {} does not exist yet; it is made at the first scan (a \
                     network share has to be mounted by then)",
                    folder.display()
                ));
            }
        }
        if p.sends_to_paperless() {
            if p.pdf_protection == PdfProtection::Password {
                r.errors.push(format!(
                    "{name}: Paperless-ngx cannot read PDFs with a password; use PDF/A or save \
                     into the folder only"
                ));
            }
            match paperless::base_url(&p.paperless_url) {
                Err(e) => r.errors.push(format!("{name}: Paperless-ngx address: {e}")),
                Ok(_) if paperless::is_plain_http(&p.paperless_url) => r.warnings.push(format!(
                    "{name}: Paperless-ngx is reached over plain http; the token crosses the \
                     network unencrypted"
                )),
                Ok(_) => {}
            }
            if !has(Kind::PaperlessToken, &p.id) {
                r.errors.push(format!(
                    "{name} sends to Paperless-ngx but has no API token: put \"paperless_token\" \
                     into {SECRETS} or set {ENV_TOKEN}"
                ));
            }
        }
        if p.sends_to_webdav() {
            match webdav::base_url(&p.webdav_url) {
                Err(e) => r.errors.push(format!("{name}: WebDAV address: {e}")),
                Ok(_) if webdav::is_plain_http(&p.webdav_url) => r.warnings.push(format!(
                    "{name}: WebDAV is reached over plain http; the password crosses the \
                     network unencrypted"
                )),
                Ok(_) => {}
            }
            if let Err(e) = webdav::folder_parts(&p.webdav_folder) {
                r.errors.push(format!("{name}: \"webdav_folder\": {e}"));
            }
            if p.webdav_user.trim().is_empty() {
                r.errors.push(format!(
                    "{name} uploads to WebDAV but \"webdav_user\" is empty"
                ));
            }
            if !has(Kind::WebdavPassword, &p.id) {
                r.errors.push(format!(
                    "{name} uploads to WebDAV but has no password: put \"webdav_password\" into \
                     {SECRETS} or set {ENV_WEBDAV_PASSWORD}"
                ));
            }
        }
        if p.sends_to_s3() {
            if let Err(e) = p.s3.checked() {
                r.errors.push(format!("{name}: \"s3\": {e}"));
            }
            if s3::is_plain_http(&p.s3) {
                r.warnings.push(format!(
                    "{name}: S3 is reached over plain http; the scans cross the network \
                     unencrypted"
                ));
            }
            if !has(Kind::S3Secret, &p.id) {
                r.errors.push(format!(
                    "{name} uploads to S3 but has no secret key: put \"s3_secret\" into {SECRETS} \
                     or set {ENV_S3_SECRET}"
                ));
            }
        }
        if needs(p, Kind::PdfPassword) && !has(Kind::PdfPassword, &p.id) {
            r.errors.push(format!(
                "{name} saves PDFs with a password but none is given: put \"pdf_password\" into \
                 {SECRETS} or set {ENV_PASSWORD}"
            ));
        }
    }
    r
}

/// The folder for scans that could not be saved where their profile says (see
/// [`crate::service`]): `unsaved` in the configuration folder.
pub fn fallback_folder(dir: &Path) -> PathBuf {
    dir.join("unsaved")
}

/// A store for the service: in memory, filled from the secrets file and the environment; the
/// system's credential store is never asked (there is none on a headless machine).
pub fn new_store() -> std::sync::Arc<MemoryStore> {
    std::sync::Arc::new(MemoryStore::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lectoscan_app::profiles::{Destination, SaveTarget};

    #[test]
    fn a_new_service_saves_below_the_scans_folder_in_the_chosen_language() {
        let scans = std::env::temp_dir().join("scans");
        let mut s = first_settings(&scans, Lang::En);
        let names = |s: &Settings| {
            s.profiles
                .iter()
                .map(|p| (p.name.clone(), p.folder.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(s.profiles.len(), 5);
        assert!(s.profiles.iter().all(|p| p.folder.starts_with(&scans)));
        assert!(
            check_profiles(&s, &MemoryStore::default())
                .errors
                .is_empty()
        );
        let id = s.profile.clone();
        s.profiles[1].name = "My own".into();
        let own = names(&s)[1].clone();
        translate_first(&mut s, &scans, Lang::En, Lang::De);
        let now = names(&s);
        assert_eq!(now[0], ("Dokument".into(), scans.join("Dokument")));
        assert_eq!(now[1], own);
        assert_eq!(now[4].0, "Automatisch");
        assert_eq!((s.profile, s.folder), (id, scans.join("Dokument")));
    }

    #[test]
    fn a_renamed_profile_keeps_its_secrets() {
        let dir = std::env::temp_dir().join(format!("lectoscan-keep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(SECRETS);
        keep_profile_secrets(&path, "Post", "p1", false).unwrap();
        assert!(!path.exists());
        let text = r#"{"api_token":"0123456789abcdef","profiles":{"Post":{"pdf_password":"x"}}}"#;
        write_private(&path, text).unwrap();
        keep_profile_secrets(&path, "Post", "p1", false).unwrap();
        let f = read_secrets(&path, true).unwrap();
        assert_eq!(f.profiles["p1"].pdf_password.as_deref(), Some("x"));
        assert!(!f.profiles.contains_key("Post"));
        assert_eq!(f.api_token.as_deref(), Some("0123456789abcdef"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn secrets_typed_in_the_browser_are_there_at_the_next_start() {
        let dir = std::env::temp_dir().join(format!("lectoscan-typed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(SECRETS);
        store_profile_secrets(&path, "p1", &[("s3_secret", None)]).unwrap();
        assert!(!path.exists(), "nothing to keep, no file");
        let text = r#"{"profiles":{"Post":{"pdf_password":"x"},"Other":{"pdf_password":"y"}}}"#;
        write_private(&path, text).unwrap();
        let typed = [("paperless_token", Some("t")), ("s3_secret", None)];
        keep_profile_secrets(&path, "Post", "p1", false).unwrap();
        store_profile_secrets(&path, "p1", &typed).unwrap();
        let f = read_secrets(&path, true).unwrap();
        assert_eq!(f.profiles["p1"].paperless_token.as_deref(), Some("t"));
        assert_eq!(f.profiles["p1"].pdf_password.as_deref(), Some("x"));
        assert_eq!(f.profiles["Other"].pdf_password.as_deref(), Some("y"));
        store_profile_secrets(&path, "p1", &[("paperless_token", None)]).unwrap();
        let f = read_secrets(&path, true).unwrap();
        assert_eq!(f.profiles["p1"].paperless_token, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn profile(name: &str, id: &str) -> Profile {
        Profile {
            id: id.into(),
            name: name.into(),
            folder: std::env::temp_dir(),
            ..Profile::default()
        }
    }

    fn paperless(name: &str, id: &str) -> Profile {
        Profile {
            destination: Destination::Paperless,
            paperless_url: "https://paperless.example".into(),
            ..profile(name, id)
        }
    }

    fn locked(name: &str, id: &str) -> Profile {
        Profile {
            pdf_protection: PdfProtection::Password,
            ..profile(name, id)
        }
    }

    fn settings(profiles: Vec<Profile>) -> Settings {
        Settings {
            profiles,
            ..Settings::default()
        }
    }

    #[test]
    fn a_profile_entry_wins_over_the_environment_which_wins_over_the_file_default() {
        let s = settings(vec![
            paperless("Rechnungen", "p1"),
            paperless("Archiv", "p2"),
            locked("Privat", "p3"),
            profile("Plain", "p4"),
        ]);
        let file: SecretsFile = serde_json::from_str(
            r#"{"paperless_token": "file-token", "pdf_password": "file-pw",
                "profiles": {"Rechnungen": {"paperless_token": "own-token"},
                             "p3": {"pdf_password": "own-pw"},
                             "Gone": {"pdf_password": "x"}}}"#,
        )
        .unwrap();
        let env = EnvSecrets {
            paperless_token: Some("env-token".into()),
            ..EnvSecrets::default()
        };
        let store = MemoryStore::default();
        let filled = fill_store(&s, &file, &env, &store).unwrap();
        let get = |k, id| store.get(k, id).unwrap();
        assert_eq!(
            get(Kind::PaperlessToken, "p1").as_deref(),
            Some("own-token")
        );
        assert_eq!(
            get(Kind::PaperlessToken, "p2").as_deref(),
            Some("env-token")
        );
        assert_eq!(get(Kind::PdfPassword, "p3").as_deref(), Some("own-pw"));
        assert_eq!(
            get(Kind::PaperlessToken, "p4"),
            None,
            "only what a profile needs"
        );
        assert_eq!(get(Kind::PdfPassword, "p4"), None);
        assert_eq!(filled.unknown, ["Gone"]);
        assert_eq!(filled.values.len(), 3);
        assert!(check_profiles(&s, &store).errors.is_empty());
    }

    #[test]
    fn missing_secrets_and_bad_values_are_named_per_profile() {
        let mut odd = profile("Odd", "p5");
        odd.dpi = 400;
        odd.folder = PathBuf::from("Scans");
        let mut bad_url = paperless("Bad", "p6");
        bad_url.paperless_url = "ftp://paperless.example".into();
        let s = settings(vec![
            paperless("Rechnungen", "p1"),
            locked("Privat", "p3"),
            odd,
            bad_url,
        ]);
        let store = MemoryStore::default();
        let r = check_profiles(&s, &store);
        let all = r.errors.join("\n");
        assert!(
            all.contains("profile \"Rechnungen\" sends to Paperless-ngx but has no API token"),
            "{all}"
        );
        assert!(all.contains(ENV_TOKEN), "{all}");
        assert!(
            all.contains("profile \"Privat\" saves PDFs with a password"),
            "{all}"
        );
        assert!(all.contains("profile \"Odd\": 400 dpi"), "{all}");
        assert!(
            all.contains("profile \"Odd\": the folder \"Scans\" is no full path"),
            "{all}"
        );
        assert!(
            all.contains("profile \"Bad\": Paperless-ngx address"),
            "{all}"
        );
    }

    #[test]
    fn plain_http_and_a_missing_folder_are_warnings() {
        let mut p = paperless("Http", "p1");
        p.paperless_url = "http://192.0.2.10:8000".into();
        p.destination = Destination::Both;
        p.folder = std::env::temp_dir().join("lectoscan-service-no-such-folder");
        let mut s = settings(vec![p]);
        let store = MemoryStore::default();
        store.set(Kind::PaperlessToken, "p1", "t").unwrap();
        let r = check_profiles(&s, &store);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(r.warnings.len(), 2, "{:?}", r.warnings);
        // the automatic profile saves nothing into a folder of its own
        s.profiles[0].automatic = true;
        let r = check_profiles(&s, &store);
        assert_eq!(r.warnings.len(), 1, "{:?}", r.warnings);
    }

    #[test]
    fn a_webdav_profile_needs_address_user_and_password() {
        let mut p = profile("Cloud", "p1");
        p.folder = std::env::temp_dir().join("lectoscan-not-there");
        p.webdav_url = "https://cloud.example/dav".into();
        p.webdav_user = "lecto".into();
        p.set_targets(vec![SaveTarget::Webdav]);
        let s = settings(vec![p.clone()]);
        let store = MemoryStore::default();
        let report = check_profiles(&s, &store);
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert!(report.errors[0].contains(ENV_WEBDAV_PASSWORD));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        let file: SecretsFile = serde_json::from_str(
            r#"{"webdav_password": "file", "profiles": {"Cloud": {"webdav_password": "own"}}}"#,
        )
        .unwrap();
        fill_store(&s, &file, &EnvSecrets::default(), &store).unwrap();
        let stored = store.get(Kind::WebdavPassword, "p1").unwrap();
        assert_eq!(stored.as_deref(), Some("own"));
        assert!(check_profiles(&s, &store).errors.is_empty());
        p.webdav_url = "http://nas/dav".into();
        p.webdav_user.clear();
        p.webdav_folder = "../x".into();
        let report = check_profiles(&settings(vec![p]), &store);
        assert_eq!((report.errors.len(), report.warnings.len()), (2, 1));
    }

    #[test]
    fn an_s3_profile_needs_a_bucket_and_keys() {
        let mut p = profile("Cloud", "p1");
        p.folder = std::env::temp_dir().join("lectoscan-not-there");
        p.s3 = s3::Place {
            url: "http://nas:9000".into(),
            bucket: "scans".into(),
            key_id: "lecto".into(),
            ..s3::Place::default()
        };
        p.set_targets(vec![SaveTarget::S3]);
        let s = settings(vec![p.clone()]);
        let store = MemoryStore::default();
        let report = check_profiles(&s, &store);
        assert_eq!((report.errors.len(), report.warnings.len()), (1, 1));
        assert!(report.errors[0].contains(ENV_S3_SECRET));
        let file: SecretsFile =
            serde_json::from_str(r#"{"profiles": {"Cloud": {"s3_secret": "own"}}}"#).unwrap();
        fill_store(&s, &file, &EnvSecrets::default(), &store).unwrap();
        assert_eq!(
            store.get(Kind::S3Secret, "p1").unwrap().as_deref(),
            Some("own")
        );
        assert!(check_profiles(&s, &store).errors.is_empty());
        p.s3.bucket.clear();
        assert_eq!(check_profiles(&settings(vec![p]), &store).errors.len(), 1);
    }

    #[test]
    fn a_typo_in_the_secrets_file_is_an_error_not_a_missing_value() {
        let dir =
            std::env::temp_dir().join(format!("lectoscan-service-secrets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(SECRETS);
        assert_eq!(read_secrets(&path, false), Ok(SecretsFile::default()));
        assert!(
            read_secrets(&path, true).is_err(),
            "a file given must be there"
        );
        std::fs::write(&path, r#"{"paperless_tokn": "x"}"#).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let e = read_secrets(&path, false).unwrap_err();
        assert!(e.contains("paperless_tokn"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_api_token_is_stored_beside_the_other_secrets() {
        let dir =
            std::env::temp_dir().join(format!("lectoscan-service-token-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(SECRETS);
        store_api_token(&path, "0123456789abcdef0123").unwrap();
        let first = read_secrets(&path, true).unwrap();
        assert_eq!(first.api_token.as_deref(), Some("0123456789abcdef0123"));
        std::fs::write(&path, r#"{"paperless_token": "pt", "mqtt_password": "mp"}"#).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        store_api_token(&path, "fedcba9876543210fedc").unwrap();
        let f = read_secrets(&path, true).unwrap();
        assert_eq!(f.paperless_token.as_deref(), Some("pt"));
        assert_eq!(f.api_token.as_deref(), Some("fedcba9876543210fedc"));
        assert_eq!(mqtt_password(&f).as_deref(), Some("mp"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let short = SecretsFile {
            api_token: Some("short".into()),
            ..SecretsFile::default()
        };
        assert!(api_token(&short).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_secrets_file_others_can_read_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir =
            std::env::temp_dir().join(format!("lectoscan-service-mode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(SECRETS);
        std::fs::write(&path, r#"{"paperless_token": "x"}"#).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let e = read_secrets(&path, false).unwrap_err();
        assert!(e.contains("chmod 600"), "{e}");
        assert!(!e.contains("\"x\""), "the value is never shown: {e}");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(read_secrets(&path, false).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_settings_file_must_be_there_and_be_an_object() {
        let dir =
            std::env::temp_dir().join(format!("lectoscan-service-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(
            check_settings_file(&dir)
                .unwrap_err()
                .contains("lectoscan-service import")
        );
        std::fs::write(dir.join(SETTINGS), "{\"folder\": \"/scans\",}").unwrap();
        assert!(
            check_settings_file(&dir)
                .unwrap_err()
                .contains("not valid JSON")
        );
        std::fs::write(dir.join(SETTINGS), "[]").unwrap();
        assert!(
            check_settings_file(&dir)
                .unwrap_err()
                .contains("JSON object")
        );
        std::fs::write(dir.join(SETTINGS), "{\"folder\": \"/scans\"}").unwrap();
        assert_eq!(check_settings_file(&dir), Ok(()));
        assert!(
            check_identity(&dir)
                .unwrap_err()
                .contains("lectoscan-service pair")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
