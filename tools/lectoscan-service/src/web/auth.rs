//! Who may use the web interface: one password, chosen at the first opening with a code from the
//! log, and the browsers signed in. Only a salted hash of the password is kept (`web.json`).

use std::collections::HashMap;
use std::net::IpAddr;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use lectoscan_app::i18n::{t, tf};
use lectoscan_automation::{new_token, same_token};
use ring::pbkdf2;
use serde::{Deserialize, Serialize};

use crate::config::write_private;

/// The file with the password's hash, in the configuration folder.
pub const FILE: &str = "web.json";
pub const MIN_PASSWORD: usize = 10;
const MAX_PASSWORD: usize = 200;
/// A browser unused this long signs in again.
const SESSION: Duration = Duration::from_secs(30 * 24 * 3600);
const MAX_SESSIONS: usize = 100;
/// After this many wrong passwords or codes an address waits.
const TRIES: u32 = 5;
const WAIT: Duration = Duration::from_secs(60);
const MAX_ADDRESSES: usize = 1000;
/// Letters and digits that are not mistaken for one another.
const CODE_LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
#[cfg(not(test))]
const ROUNDS: u32 = 600_000;
#[cfg(test)]
const ROUNDS: u32 = 1_000;

#[derive(Clone, Serialize, Deserialize)]
struct Stored {
    salt: String,
    hash: String,
    rounds: NonZeroU32,
}

/// Why somebody is not let in, for the page.
#[derive(Debug, PartialEq, Eq)]
pub enum Denied {
    /// Too many tries from this address.
    Wait,
    /// Wrong code or password.
    Wrong(String),
    /// The new password cannot be used, or something could not be stored.
    Unusable(String),
}

impl Denied {
    pub fn message(&self) -> String {
        match self {
            Denied::Wait => t("web.auth.wait"),
            Denied::Wrong(m) | Denied::Unusable(m) => m.clone(),
        }
    }
}

pub struct Access {
    path: PathBuf,
    stored: Mutex<Option<Stored>>,
    /// The code for choosing the password; `None` once it is chosen.
    code: Mutex<Option<String>>,
    sessions: Mutex<HashMap<String, Instant>>,
    tries: Mutex<HashMap<IpAddr, (u32, Instant)>>,
    /// One password is checked at a time: each check is slow on purpose.
    checking: tokio::sync::Mutex<()>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.is_ascii() || !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// A code such as `K7QF-2M9X`.
fn new_code() -> Result<String, String> {
    let bytes = unhex(&new_token()?).unwrap_or_default();
    let c: String = bytes
        .iter()
        .take(8)
        .map(|b| char::from(CODE_LETTERS[usize::from(b % 32)]))
        .collect();
    Ok(format!("{}-{}", &c[..4], &c[4..]))
}

/// A code as compared: without the dash and spaces, in capitals.
fn plain_code(c: &str) -> String {
    c.chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_uppercase()
}

fn usable(password: &str) -> Result<(), Denied> {
    let n = password.chars().count();
    if n < MIN_PASSWORD {
        return Err(Denied::Unusable(tf(
            "web.auth.short",
            &[("n", &MIN_PASSWORD.to_string())],
        )));
    }
    if n > MAX_PASSWORD {
        return Err(Denied::Unusable(t("web.auth.long")));
    }
    Ok(())
}

async fn slow<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, Denied> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| Denied::Unusable(e.to_string()))
}

/// The address tries are counted for: an IPv6 network of a home counts as one.
fn counted(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(a) => {
            let net = u128::from(a) >> 64 << 64;
            IpAddr::V6(net.into())
        }
        v4 => v4,
    }
}

impl Access {
    /// Reads the password's hash from `dir`. Without the file a code is made for choosing a
    /// password. A file that cannot be read is an error, never a new first opening.
    pub fn load(dir: &Path) -> Result<Access, String> {
        let path = dir.join(FILE);
        let stored = match std::fs::read_to_string(&path) {
            Ok(text) => Some(
                serde_json::from_str::<Stored>(&text)
                    .map_err(|e| format!("{} cannot be read: {e}", path.display()))?,
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("{} cannot be read: {e}", path.display())),
        };
        let code = match stored {
            Some(_) => None,
            None => Some(new_code()?),
        };
        Ok(Access {
            path,
            stored: Mutex::new(stored),
            code: Mutex::new(code),
            sessions: Mutex::default(),
            tries: Mutex::default(),
            checking: tokio::sync::Mutex::new(()),
        })
    }

    /// The code to show in the log while no password is chosen.
    pub fn code(&self) -> Option<String> {
        lock(&self.code).clone()
    }

    pub fn has_password(&self) -> bool {
        lock(&self.stored).is_some()
    }

    fn may_try(&self, ip: IpAddr) -> Result<(), Denied> {
        let mut tries = lock(&self.tries);
        tries.retain(|_, (_, at)| at.elapsed() < WAIT);
        match tries.get(&counted(ip)) {
            Some((n, _)) if *n >= TRIES => Err(Denied::Wait),
            None if tries.len() >= MAX_ADDRESSES => Err(Denied::Wait),
            _ => Ok(()),
        }
    }

    fn wrong(&self, ip: IpAddr, why: &str) -> Denied {
        let mut tries = lock(&self.tries);
        let e = tries.entry(counted(ip)).or_insert((0, Instant::now()));
        *e = (e.0 + 1, Instant::now());
        Denied::Wrong(why.to_owned())
    }

    async fn store(&self, password: &str) -> Result<(), Denied> {
        let salt = new_token().map_err(Denied::Unusable)?;
        let (pw, bytes) = (password.to_owned(), salt.clone().into_bytes());
        let rounds = NonZeroU32::new(ROUNDS).unwrap_or(NonZeroU32::MIN);
        let hash = slow(move || {
            let mut out = [0u8; 32];
            pbkdf2::derive(
                pbkdf2::PBKDF2_HMAC_SHA256,
                rounds,
                &bytes,
                pw.as_bytes(),
                &mut out,
            );
            hex(&out)
        })
        .await?;
        let new = Stored { salt, hash, rounds };
        let text = serde_json::to_string_pretty(&new).unwrap_or_default();
        write_private(&self.path, &text).map_err(|e| {
            Denied::Unusable(tf("web.auth.not_stored", &[("error", &e.to_string())]))
        })?;
        *lock(&self.stored) = Some(new);
        Ok(())
    }

    async fn is_password(&self, password: &str) -> Result<bool, Denied> {
        let Some(s) = lock(&self.stored).clone() else {
            return Ok(false);
        };
        let pw = password.to_owned();
        slow(move || {
            unhex(&s.hash).is_some_and(|h| {
                pbkdf2::verify(
                    pbkdf2::PBKDF2_HMAC_SHA256,
                    s.rounds,
                    s.salt.as_bytes(),
                    pw.as_bytes(),
                    &h,
                )
                .is_ok()
            })
        })
        .await
    }

    /// The first opening: chooses the password with the code from the log; returns the session.
    pub async fn setup(&self, ip: IpAddr, code: &str, password: &str) -> Result<String, Denied> {
        let _one = self.checking.lock().await;
        self.may_try(ip)?;
        let expected = self.code().map(|c| plain_code(&c)).unwrap_or_default();
        if expected.is_empty() || !same_token(plain_code(code).as_bytes(), expected.as_bytes()) {
            return Err(self.wrong(ip, &t("web.auth.wrong_code")));
        }
        usable(password)?;
        self.store(password).await?;
        *lock(&self.code) = None;
        self.new_session()
    }

    pub async fn login(&self, ip: IpAddr, password: &str) -> Result<String, Denied> {
        let _one = self.checking.lock().await;
        self.may_try(ip)?;
        if password.chars().count() > MAX_PASSWORD || !self.is_password(password).await? {
            return Err(self.wrong(ip, &t("web.auth.wrong_password")));
        }
        lock(&self.tries).remove(&counted(ip));
        self.new_session()
    }

    /// Changes the password; every other browser has to sign in again. Returns the new session.
    pub async fn change(&self, ip: IpAddr, old: &str, new: &str) -> Result<String, Denied> {
        let _one = self.checking.lock().await;
        self.may_try(ip)?;
        if old.chars().count() > MAX_PASSWORD || !self.is_password(old).await? {
            return Err(self.wrong(ip, &t("web.auth.wrong_password")));
        }
        usable(new)?;
        self.store(new).await?;
        lock(&self.sessions).clear();
        self.new_session()
    }

    fn new_session(&self) -> Result<String, Denied> {
        let token = new_token().map_err(Denied::Unusable)?;
        let mut all = lock(&self.sessions);
        all.retain(|_, used| used.elapsed() < SESSION);
        if all.len() >= MAX_SESSIONS
            && let Some(oldest) = all
                .iter()
                .min_by_key(|(_, at)| **at)
                .map(|(k, _)| k.clone())
        {
            all.remove(&oldest);
        }
        all.insert(token.clone(), Instant::now());
        Ok(token)
    }

    /// Whether `token` is a browser signed in; using it keeps it signed in.
    pub fn signed_in(&self, token: &str) -> bool {
        let mut all = lock(&self.sessions);
        match all.get_mut(token) {
            Some(used) if used.elapsed() < SESSION => {
                *used = Instant::now();
                true
            }
            _ => false,
        }
    }

    pub fn logout(&self, token: &str) {
        lock(&self.sessions).remove(token);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 7));
    const OTHER: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 8));

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lectoscan-auth-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[tokio::test]
    async fn the_password_is_chosen_with_the_code_and_kept_as_a_hash() {
        let d = dir("setup");
        let a = Access::load(&d).unwrap();
        let code = a.code().unwrap();
        assert!(matches!(
            a.setup(HOME, "AAAA-AAAA", "made-up-word").await,
            Err(Denied::Wrong(_))
        ));
        assert!(matches!(
            a.setup(HOME, &code, "short").await,
            Err(Denied::Unusable(_))
        ));
        assert!(!a.has_password());
        // typed in small letters and without the dash
        let typed = code.replace('-', " ").to_lowercase();
        let s = a.setup(HOME, &typed, "made-up-word").await.unwrap();
        assert!(a.signed_in(&s) && !a.signed_in("") && !a.signed_in(&code));
        // the code works once
        assert!(a.code().is_none());
        assert!(a.setup(OTHER, &code, "another-word").await.is_err());
        assert!(a.setup(OTHER, "", "another-word").await.is_err());
        let text = std::fs::read_to_string(d.join(FILE)).unwrap();
        assert!(!text.contains("made-up-word"));
        // after a restart: no code, the same password
        let b = Access::load(&d).unwrap();
        assert!(b.code().is_none() && b.has_password() && !b.signed_in(&s));
        assert!(b.login(HOME, "made-up-word").await.is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn wrong_passwords_make_an_address_wait() {
        let d = dir("wait");
        let a = Access::load(&d).unwrap();
        let code = a.code().unwrap();
        a.setup(HOME, &code, "made-up-word").await.unwrap();
        for _ in 0..TRIES {
            assert!(matches!(
                a.login(OTHER, "guess").await,
                Err(Denied::Wrong(_))
            ));
        }
        assert_eq!(a.login(OTHER, "made-up-word").await, Err(Denied::Wait));
        assert!(a.login(HOME, "made-up-word").await.is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn a_new_password_signs_the_others_out() {
        let d = dir("change");
        let a = Access::load(&d).unwrap();
        let code = a.code().unwrap();
        let one = a.setup(HOME, &code, "made-up-word").await.unwrap();
        assert!(a.change(HOME, "wrong", "another-word").await.is_err());
        assert!(a.signed_in(&one));
        let two = a
            .change(HOME, "made-up-word", "another-word")
            .await
            .unwrap();
        assert!(!a.signed_in(&one) && a.signed_in(&two));
        assert!(a.login(HOME, "made-up-word").await.is_err());
        a.logout(&two);
        assert!(!a.signed_in(&two));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_broken_file_is_no_first_opening() {
        let d = dir("broken");
        std::fs::write(d.join(FILE), "{").unwrap();
        assert!(Access::load(&d).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_ipv6_home_counts_as_one_address() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert_eq!(
            counted(ip("2001:db8:1:2::1")),
            counted(ip("2001:db8:1:2:9::7"))
        );
        assert_ne!(
            counted(ip("2001:db8:1:2::1")),
            counted(ip("2001:db8:1:3::1"))
        );
        assert_eq!(counted(ip("::ffff:192.0.2.7")), HOME);
    }
}
