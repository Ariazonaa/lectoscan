//! The ScanSnap iX2500: sessions, pairing and scans over its JSON API on HTTPS, next to the
//! `ssNR` tunnel of the iX1500 and iX1600 (it is no SCSI tunnel). The requests and replies are in
//! [`lectoscan_proto::ix2500`]; facts and their sections come from snapctl's
//! `docs/protocol.md` (MIT, <https://github.com/thecodinglab/snapctl>, commit `5153f31`). Not tried
//! on a real iX2500 yet.
//!
//! - Identifying: `GET device-info` without a session, on a connection that accepts any key
//!   (no secret is sent on it), names the serial number and shows the scanner's key.
//! - Trust: the key is pinned per serial number at the first pairing ([`Trust`]); later
//!   connections accept only that key, a changed one is [`Error::CertificateChanged`].
//! - Pairing ([`pair`]): approval on the touch panel (section 6.2), session, registration
//!   (section 6.4), one profile so the panel lists this computer (sections 7.1 to 7.5).
//! - Scanning ([`Ix2500::scan_until`]): lock, task, begin, page loop, cleanup (sections 8 to 11);
//!   pages are the scanner's JPEGs and go into the same pipeline as the iX1600's.
//! - The Scan button: polled in the hardware status (section 13.2).

mod http;
mod tls;
mod trust;

pub use tls::{Pin, cert_hash, pin_of, spki};
pub use trust::{Known, Trust};

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::Arc;
use std::time::Duration;

use lectoscan_proto::Status;
use lectoscan_proto::ix2500::{self as api, Approval, Detected, DeviceNames, Problem};
use lectoscan_proto::model::IX2500;
use lectoscan_proto::scsi::{Inquiry, Side};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

use self::http::{Reply, Request};
use self::tls::PinPolicy;
use crate::{Endpoint, Error, Identity, Page, PanelProfile, ScanSettings, Stop};

/// The name the panel lists this computer under (the profile's `destination`, section 7.4).
pub const PANEL_NAME: &str = "Lectoscan";
/// How long the panel's prompt is waited for (snapctl `src/ops/pair.rs` `APPROVAL_TIMEOUT`).
pub const APPROVAL_WAIT: Duration = Duration::from_secs(120);
/// Time between two looks at the approval (section 6.2, step 3).
const APPROVAL_POLL: Duration = Duration::from_secs(1);
/// The session is kept alive by a status read this often (section 6.5).
const KEEP_ALIVE: Duration = Duration::from_secs(10);
/// Status reads closer together than this answer the last one again: every read is a new TLS
/// connection, and the window polls every 250 ms (snapctl polls once a second, section 13.2).
const STATUS_EVERY: Duration = Duration::from_millis(500);
/// Tries of `images/info` that answer "not ready" (section 9.2, step 1).
const INFO_RETRIES: u32 = 3;
/// Replies without a new page before a scan gives up (snapctl `MAX_IDLE_REPLIES`).
const MAX_IDLE: u32 = 60;
/// The same once the person stopped the scan: a sheet passes in less than these.
const IDLE_CANCELLED: u32 = 12;
/// Pause between such replies.
const IDLE_PAUSE: Duration = Duration::from_millis(500);

const JSON: &str = "application/json; charset=UTF-8";

/// The `local_id` of this computer (section 6.1): the identity's user ID when it is 32 hex
/// digits (as Lectoscan's own identities are), else the first 16 bytes of its SHA-256.
pub fn local_id(id: &Identity) -> [u8; 16] {
    let raw = api::from_hex(&id.user_id).filter(|b| b.len() == 16);
    match raw {
        Some(b) => b.try_into().unwrap_or([0; 16]),
        None => {
            let d = Sha256::digest(id.user_id.as_bytes());
            d[..16].try_into().unwrap_or([0; 16])
        }
    }
}

/// The profile ID for the panel: the identity's profile ID when it is 32 lower-case hex digits,
/// else the first 16 bytes of its SHA-256 (section 7.4: a UUID as 32 lower-case hex digits).
fn prof_id(id: &Identity) -> String {
    match api::from_hex(&id.prof_id).filter(|b| b.len() == 16) {
        Some(b) => api::lower_hex(&b),
        None => api::lower_hex(&Sha256::digest(id.prof_id.as_bytes())[..16]),
    }
}

/// The approval response: lower-case hex of SHA-256(local_id bytes, challenge bytes) (section
/// 6.2, step 2).
fn approval_response(lid: &[u8; 16], challenge: &str) -> Result<String, Error> {
    let input = api::response_input(lid, challenge)
        .ok_or_else(|| Error::Protocol("approval: the challenge is not hex".into()))?;
    Ok(api::lower_hex(&Sha256::digest(&input)))
}

fn addr(ep: &Endpoint) -> SocketAddrV4 {
    SocketAddrV4::new(ep.ip, ep.https_port)
}

/// This computer's name for the registration (section 6.4).
fn computer_name() -> String {
    let name = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "PC".to_owned());
    name.chars()
        .filter(|c| c.is_ascii_graphic())
        .take(32)
        .collect()
}

fn mac_text(mac: [u8; 6]) -> String {
    mac.iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// The device lock's local time (section 8.1).
fn now_text() -> String {
    let now = time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    api::system_time(
        (
            now.year(),
            u8::from(now.month()),
            now.day(),
            now.hour(),
            now.minute(),
            now.second(),
        ),
        now.offset().whole_seconds(),
    )
}

fn dos_now() -> api::zip::DosTime {
    let now = time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    api::zip::DosTime::new(
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second(),
    )
}

/// An error reply, kept with what it says.
fn rejected(what: &str, p: &Problem) -> Error {
    Error::Rejected(format!("{what}: {}", p.describe()))
}

/// The API of one scanner: requests one at a time (one connection each), with the pin and,
/// once a session is open, its token.
#[derive(Debug)]
struct Api {
    addr: SocketAddrV4,
    pin: PinPolicy,
    lid: String,
    token: Mutex<Option<String>>,
    /// One request at a time: the keep-alive waits for the scan's requests.
    gate: Mutex<()>,
}

impl Api {
    fn new(addr: SocketAddrV4, pin: PinPolicy, lid: &[u8; 16]) -> Api {
        Api {
            addr,
            pin,
            lid: api::upper_hex(lid),
            token: Mutex::new(None),
            gate: Mutex::new(()),
        }
    }

    async fn send(
        &self,
        method: &'static str,
        path: &str,
        query: &str,
        body: Option<(&str, &[u8])>,
        with_token: bool,
    ) -> Result<(Reply, http::Seen), Error> {
        let token = if with_token {
            self.token.lock().await.clone()
        } else {
            None
        };
        let _one = self.gate.lock().await;
        http::send(
            self.addr,
            self.pin,
            &Request {
                method,
                path,
                query,
                token: token.as_deref(),
                body,
            },
        )
        .await
    }

    async fn get(&self, path: &str, query: &str) -> Result<Reply, Error> {
        Ok(self.send("GET", path, query, None, true).await?.0)
    }

    async fn post(&self, path: &str, body: &Value) -> Result<Reply, Error> {
        let bytes = body.to_string().into_bytes();
        Ok(self
            .send("POST", path, "", Some((JSON, &bytes)), true)
            .await?
            .0)
    }

    /// `body` as JSON when the status is 200 (`null` for an empty body), else the error reply.
    fn json(reply: Reply) -> Result<Value, Problem> {
        if reply.status != 200 {
            return Err(Problem::parse(reply.status, &reply.body));
        }
        if reply.body.iter().all(u8::is_ascii_whitespace) {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_slice(&reply.body).unwrap_or(Value::Null))
    }

    /// A call that must succeed.
    async fn call_get(&self, what: &str, path: &str, query: &str) -> Result<Value, Error> {
        Self::json(self.get(path, query).await?).map_err(|p| rejected(what, &p))
    }

    async fn call_post(&self, what: &str, path: &str, body: &Value) -> Result<Value, Error> {
        Self::json(self.post(path, body).await?).map_err(|p| rejected(what, &p))
    }

    async fn hardware_status(&self) -> Result<Vec<u8>, Error> {
        let v = self
            .call_get(
                "hardware status",
                api::HARDWARE_STATUS,
                &api::status_query(&self.lid),
            )
            .await?;
        api::hardware_status(&v)
            .ok_or_else(|| Error::Protocol("hardware status: no 48-byte block in the reply".into()))
    }

    /// `session create` with the approved key; a refused key is [`Error::NotPaired`] (section
    /// 6.3: 401 `authentication_error` or 400 with `error_code` 0).
    async fn open_session(&self, key: &str) -> Result<(), Error> {
        let reply = self
            .send(
                "POST",
                api::SESSION,
                "",
                Some((
                    JSON,
                    api::session_create(&self.lid, key).to_string().as_bytes(),
                )),
                false,
            )
            .await?
            .0;
        match Self::json(reply) {
            Ok(v) => {
                let token = api::session_id(&v)
                    .ok_or_else(|| Error::Protocol("session: no session_id in the reply".into()))?;
                *self.token.lock().await = Some(token.to_owned());
                Ok(())
            }
            Err(p) if p.status == 401 || (p.status == 400 && p.error_code == Some(0)) => {
                Err(Error::NotPaired)
            }
            Err(p) => Err(rejected("session", &p)),
        }
    }

    /// `session delete`; the token is gone either way.
    async fn close_session(&self) -> Result<(), Error> {
        if self.token.lock().await.is_none() {
            return Ok(());
        }
        let r = self
            .call_post(
                "session delete",
                api::SESSION,
                &api::write_body("delete", None),
            )
            .await;
        *self.token.lock().await = None;
        r.map(drop)
    }

    async fn unlock(&self, function: u8) -> Result<(), Error> {
        self.call_post("unlock", api::UNLOCK, &api::unlock(&self.lid, function))
            .await
            .map(drop)
    }
}

/// What `device-info` says and which key the scanner showed while it said it.
struct Identified {
    names: DeviceNames,
    /// The fields the names were looked for in.
    fields: String,
    serial: String,
    cert: Vec<u8>,
    pin: Pin,
}

/// Asks the scanner who it is, on a connection that accepts any key: nothing secret is sent on
/// it. `serial_hint` (from the discovery reply) is used when device-info names none.
async fn identify(ep: &Endpoint, serial_hint: Option<String>) -> Result<Identified, Error> {
    let (reply, seen) = http::send(
        addr(ep),
        PinPolicy::Capture,
        &Request {
            method: "GET",
            path: api::DEVICE_INFO,
            query: api::DEVICE_INFO_QUERY,
            token: None,
            body: None,
        },
    )
    .await?;
    let cert = seen
        .cert
        .ok_or_else(|| Error::Protocol("the scanner presented no certificate".into()))?;
    let pin = tls::pin_of(&cert)
        .ok_or_else(|| Error::Protocol("the scanner's certificate is unreadable".into()))?;
    let (names, fields) = Api::json(reply)
        .map(|v| (api::device_names(&v), api::field_names(&v)))
        .unwrap_or_default();
    let serial = names
        .serial()
        .map(str::to_owned)
        .or(serial_hint)
        .ok_or_else(|| Error::Protocol("the scanner names no serial number".into()))?;
    Ok(Identified {
        names,
        fields,
        serial,
        cert,
        pin,
    })
}

/// The stored record of this scanner, checked against the key it shows now.
fn check_known(trust: &Trust, who: &Identified) -> Result<Option<Known>, Error> {
    let known = trust.get(&who.serial)?;
    if let Some(k) = &known
        && k.spki_sha256 != api::lower_hex(&who.pin)
    {
        return Err(Error::CertificateChanged {
            pinned: k.spki_sha256.clone(),
            presented: api::lower_hex(&who.pin),
        });
    }
    Ok(known)
}

fn pin_from_hex(s: &str) -> Result<Pin, Error> {
    api::from_hex(s)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| Error::Identity("the stored key of the scanner is damaged".into()))
}

/// Withdraws the prompt on the panel; errors only go to the log line of the caller.
async fn withdraw(api: &Api, response: &str) {
    let _ = api
        .send(
            "POST",
            api::AUTH_POST,
            "",
            Some((
                JSON,
                api::auth_cancel(&api.lid, response).to_string().as_bytes(),
            )),
            false,
        )
        .await;
}

/// Asks for the approval on the touch panel and waits up to `wait` for it (section 6.2).
async fn approve(api: &Api, wait: Duration) -> Result<String, Error> {
    let created = api
        .send(
            "POST",
            api::AUTH_POST,
            "",
            Some((JSON, api::auth_create(&api.lid).to_string().as_bytes())),
            false,
        )
        .await?
        .0;
    let v = match Api::json(created) {
        Ok(v) => v,
        // section 12.1: `auth-info create` error_code 1 is "busy, another approval pending"
        Err(p) if p.error_code == Some(api::CODE_ONE) => return Err(Error::Busy),
        Err(p) => return Err(rejected("approval", &p)),
    };
    let challenge = api::challenge(&v)
        .ok_or_else(|| Error::Protocol("approval: no challenge in the reply".into()))?;
    let lid: [u8; 16] = api::from_hex(&api.lid)
        .and_then(|b| b.try_into().ok())
        .unwrap_or([0; 16]);
    let response = approval_response(&lid, challenge)?;
    let query = api::auth_poll_query(&api.lid, &response);
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let polled = api.send("GET", api::AUTH_GET, &query, None, false).await;
        let status = match polled {
            Ok((r, _)) => match Api::json(r) {
                Ok(v) => api::parse_approval(&v),
                Err(p) => {
                    withdraw(api, &response).await;
                    return Err(rejected("approval", &p));
                }
            },
            Err(e) => {
                withdraw(api, &response).await;
                return Err(e);
            }
        };
        match status {
            Some(Approval::Approved(key)) => return Ok(key),
            Some(Approval::Denied) => return Err(Error::ApprovalDenied),
            Some(Approval::Expired) => return Err(Error::ApprovalExpired),
            Some(Approval::Waiting) => {}
            Some(Approval::Other(n)) => {
                withdraw(api, &response).await;
                return Err(Error::Protocol(format!("approval: unknown status {n}")));
            }
            None => {
                withdraw(api, &response).await;
                return Err(Error::Protocol("approval: unreadable reply".into()));
            }
        }
        if tokio::time::Instant::now() + APPROVAL_POLL > deadline {
            withdraw(api, &response).await;
            return Err(Error::ApprovalExpired);
        }
        tokio::time::sleep(APPROVAL_POLL).await;
    }
}

/// Registers this computer as a connector, `selected: 0` (section 6.4).
async fn register(api: &Api, ep: &Endpoint, id: &Identity) -> Result<(), Error> {
    let ip = crate::session::local_ip(ep).unwrap_or(Ipv4Addr::UNSPECIFIED);
    let name = computer_name();
    let connector = format!("{PANEL_NAME}@{name}");
    let host = api::Host {
        connector_name: &connector,
        device_name: &name,
        mac: &mac_text(id.host_mac),
        ipv4: &ip.to_string(),
        notification_port: id.host_port,
    };
    api.call_post(
        "registration",
        api::CONNECTOR_POST,
        &api::connector_register(&api.lid, &host),
    )
    .await
    .map(drop)
}

/// Whether the scanner has a connector record for this computer (section 6.4).
async fn is_registered(api: &Api) -> Result<bool, Error> {
    let v = api
        .call_get(
            "registration",
            api::CONNECTOR_GET,
            &format!("local_id={}&detail=0", api.lid),
        )
        .await?;
    Ok(api::registered(&v))
}

/// The scanner-wide profile count, read with an ID that owns none (section 7.2).
async fn total_profiles(api: &Api) -> Result<Option<u64>, Error> {
    let random: [u8; 16] = {
        let d = Sha256::digest(format!("{:?}{}", std::time::SystemTime::now(), api.lid));
        d[..16].try_into().unwrap_or([0x5A; 16])
    };
    let r = api
        .get(
            api::PROFILES_GET,
            &format!("local_id={}", api::upper_hex(&random)),
        )
        .await?;
    Ok(match Api::json(r) {
        Ok(_) => None,
        Err(p) => api::total_profiles(&p),
    })
}

/// The profiles this computer owns on the scanner, as it returns them (section 7.2); `None`
/// when it owns some but the reply cannot be read.
async fn owned_profile_list(api: &Api) -> Result<Option<Vec<Value>>, Error> {
    let r = api
        .get(api::PROFILES_GET, &format!("local_id={}", api.lid))
        .await?;
    match r.status {
        200 => Ok(api::owned_profile_list(&r.body)),
        _ => {
            let p = Problem::parse(r.status, &r.body);
            if p.error_code == Some(api::CODE_ONE) {
                Ok(Some(Vec::new()))
            } else {
                Err(rejected("profiles", &p))
            }
        }
    }
}

/// How many profiles this computer owns on the scanner (section 7.2).
async fn owned_profiles(api: &Api) -> Result<u64, Error> {
    // a reply that cannot be read counts as none: the limit is then checked more strictly
    Ok(owned_profile_list(api).await?.map_or(0, |l| l.len() as u64))
}

/// This computer's profile, then a profile for each of `folders` that has a shared folder.
fn profile_set(api: &Api, id: &Identity, folders: &[PanelProfile]) -> Vec<Value> {
    let host_id = id.host_id_hex();
    std::iter::once(api::own_profile(&api.lid, &prof_id(id), PANEL_NAME))
        .chain(
            folders
                .iter()
                .filter_map(|p| api::folder_profile(&api.lid, &host_id, p)),
        )
        .collect()
}

/// Uploads this computer's profile, which lists it on the panel, and a profile for each of
/// `folders` with a shared folder, in place of the ones it owned (section 7.3), under the settings
/// lock (section 7.5, steps 4 to 7). The unlock is sent also when the upload failed. Nothing is
/// sent when the scanner would hold more than 100 profiles.
async fn install_profiles(api: &Api, id: &Identity, folders: &[PanelProfile]) -> Result<(), Error> {
    let set = profile_set(api, id, folders);
    let owned = owned_profiles(api).await?;
    if let Some(total) = total_profiles(api).await?
        && total.saturating_sub(owned) + set.len() as u64 > api::MAX_PROFILES
    {
        return Err(Error::Rejected(format!(
            "the scanner holds {total} profiles, at most {} fit",
            api::MAX_PROFILES
        )));
    }
    let zip = api::profile_set_archive(&set, dos_now())
        .ok_or_else(|| Error::Protocol("profile archive too large".into()))?;
    api.call_post(
        "settings lock",
        api::LOCK,
        &api::lock(&api.lid, api::LOCK_SETTINGS, &now_text()),
    )
    .await?;
    let body = api::multipart(&api.lid, &zip);
    let applied = api
        .send(
            "POST",
            api::PROFILES_POST,
            "",
            Some((api::MULTIPART_TYPE, &body)),
            true,
        )
        .await
        .map(|(r, _)| Api::json(r).map_err(|p| rejected("profile", &p)))
        .and_then(|r| r);
    let unlocked = api.unlock(api::LOCK_SETTINGS).await;
    applied?;
    unlocked
}

/// What pairing with an iX2500 did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paired {
    /// The scanner's serial number.
    pub serial: String,
    /// The panel was asked for an approval (none was stored, or the stored one was refused).
    pub approved_now: bool,
    /// This computer is selected on the panel, or no computer is: it can scan now.
    pub selected: bool,
    /// SHA-256 of the pinned key, hex.
    pub spki_sha256: String,
}

/// Pairs with the iX2500 at `ep` (section 7.5): pins its key on first use, asks for the approval
/// on the touch panel when no key is stored (or the stored one is refused), registers this
/// computer and installs the profile that lists it on the panel. A key other than the pinned one
/// is [`Error::CertificateChanged`]: nothing is sent then, the user has to forget the old key on
/// purpose ([`Trust::forget`]).
pub async fn pair(ep: Endpoint, id: &Identity, trust: &Trust) -> Result<Paired, Error> {
    pair_within(ep, id, trust, APPROVAL_WAIT).await
}

/// [`pair`] with another time for the approval (tests).
pub async fn pair_within(
    ep: Endpoint,
    id: &Identity,
    trust: &Trust,
    wait: Duration,
) -> Result<Paired, Error> {
    pair_inner(ep, id, trust, wait, &[]).await
}

/// Pairs like [`pair`] and puts the shared folders of `folders` on the panel with this
/// computer's profile (as [`write_folders`] does). Pairing replaces every profile this computer
/// owns, so the app pairs with its folders, or they are gone from the panel.
pub async fn pair_with_folders(
    ep: Endpoint,
    id: &Identity,
    trust: &Trust,
    folders: &[PanelProfile],
) -> Result<Paired, Error> {
    pair_inner(ep, id, trust, APPROVAL_WAIT, folders).await
}

/// Puts the shared folders of `folders` (profiles without one are left out) on the panel, next
/// to this computer's profile and in place of the folders written before: the scanner then saves
/// to them by itself, without a computer. An empty list takes them all away again. The profiles
/// the scanner has are read first and nothing is written when they are these already (it returns
/// them as uploaded, section 7.4); `true` when they were written. Only on a paired scanner:
/// without a stored key, or with one the scanner refuses, it is [`Error::NotPaired`] and no
/// prompt appears on the panel. Unlike scanning it does not matter which computer is selected on
/// the panel (section 8.2). Profiles of other computers stay as they are (section 7.3).
pub async fn write_folders(
    ep: Endpoint,
    id: &Identity,
    trust: &Trust,
    folders: &[PanelProfile],
) -> Result<bool, Error> {
    let who = identify(&ep, None).await?;
    let key = check_known(trust, &who)?
        .and_then(|k| k.key)
        .ok_or(Error::NotPaired)?;
    let lid = local_id(id);
    let api = Api::new(addr(&ep), PinPolicy::Pinned(who.pin), &lid);
    api.open_session(&key).await?;
    let result = async {
        if owned_profile_list(&api).await? == Some(profile_set(&api, id, folders)) {
            return Ok(false);
        }
        // `apply` needs a registration in the same session (section 7.5)
        is_registered(&api).await?;
        register(&api, &ep, id).await?;
        install_profiles(&api, id, folders).await?;
        Ok(true)
    }
    .await;
    let closed = api.close_session().await;
    let written = result?;
    closed?;
    Ok(written)
}

async fn pair_inner(
    ep: Endpoint,
    id: &Identity,
    trust: &Trust,
    wait: Duration,
    folders: &[PanelProfile],
) -> Result<Paired, Error> {
    let who = identify(&ep, None).await?;
    let known = check_known(trust, &who)?;
    let lid = local_id(id);
    let api = Api::new(addr(&ep), PinPolicy::Pinned(who.pin), &lid);
    let record = |key: Option<String>| Known {
        spki_sha256: api::lower_hex(&who.pin),
        cert_sha256: api::lower_hex(&tls::cert_hash(&who.cert)),
        key,
    };
    if known.is_none() {
        // trust on first use: the key is kept before anything secret is exchanged
        trust.put(&who.serial, record(None))?;
    }
    let mut approved_now = false;
    let key = known.and_then(|k| k.key);
    let opened = match &key {
        Some(k) => api.open_session(k).await,
        None => Err(Error::NotPaired),
    };
    match opened {
        Ok(()) => {}
        Err(Error::NotPaired) => {
            let k = approve(&api, wait).await?;
            trust.put(&who.serial, record(Some(k.clone())))?;
            approved_now = true;
            api.open_session(&k).await?;
        }
        Err(e) => return Err(e),
    }
    let result = async {
        let hw = api.hardware_status().await?;
        // `apply` needs a registration in the same session (section 7.5); registering again
        // replaces the record (section 6.4)
        is_registered(&api).await?;
        register(&api, &ep, id).await?;
        install_profiles(&api, id, folders).await?;
        Ok::<_, Error>(api::panel_host(&hw).is_none_or(|h| h == lid))
    }
    .await;
    let closed = api.close_session().await;
    let selected = result?;
    closed?;
    Ok(Paired {
        serial: who.serial,
        approved_now,
        selected,
        spki_sha256: api::lower_hex(&who.pin),
    })
}

/// Aborts the keep-alive when dropped.
#[derive(Debug)]
struct KeepAlive(JoinHandle<()>);

impl Drop for KeepAlive {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// An open session with an iX2500.
#[derive(Debug)]
pub(crate) struct Ix2500 {
    api: Arc<Api>,
    ep: Endpoint,
    id: Identity,
    key: String,
    lid: [u8; 16],
    device: Inquiry,
    /// The fields of the reply that named no firmware.
    unnamed: Option<String>,
    /// The Scan button bits of the last status read; `None` before the first (the baseline).
    button: Option<bool>,
    /// The last status read and when.
    last: Option<(tokio::time::Instant, Vec<u8>)>,
    /// A scan took the lock and may not have given it back.
    job_open: bool,
    _keep_alive: KeepAlive,
}

fn keep_alive(api: Arc<Api>) -> KeepAlive {
    KeepAlive(tokio::spawn(async move {
        loop {
            tokio::time::sleep(KEEP_ALIVE).await;
            let _ = api.hardware_status().await;
        }
    }))
}

impl Ix2500 {
    /// Opens a session with the paired iX2500 at `ep`: identifies it, checks its key against the
    /// stored pin, opens the session with the approved key and registers this computer when the
    /// scanner has no record of it. Another computer selected on the panel is
    /// [`Error::NotSelected`]; no stored approval is [`Error::NotPaired`].
    pub(crate) async fn open(
        ep: Endpoint,
        id: &Identity,
        trust: &Trust,
        serial_hint: Option<String>,
    ) -> Result<Ix2500, Error> {
        let who = identify(&ep, serial_hint).await?;
        let known = check_known(trust, &who)?.ok_or(Error::NotPaired)?;
        let key = known.key.clone().ok_or(Error::NotPaired)?;
        let lid = local_id(id);
        let pin = pin_from_hex(&known.spki_sha256)?;
        let api = Arc::new(Api::new(addr(&ep), PinPolicy::Pinned(pin), &lid));
        api.open_session(&key).await?;
        let checked = async {
            let hw = api.hardware_status().await?;
            if api::panel_host(&hw).is_some_and(|h| h != lid) {
                return Err(Error::NotSelected);
            }
            if !is_registered(&api).await? {
                register(&api, &ep, id).await?;
            }
            Ok(())
        }
        .await;
        if let Err(e) = checked {
            let _ = api.close_session().await;
            return Err(e);
        }
        let n = &who.names;
        // only an iX2500 speaks this API, also when it does not say so
        let or = |s: &str, other: &str| if s.is_empty() { other } else { s }.to_owned();
        let device = Inquiry {
            vendor: or(&n.vendor, "RICOH"),
            product: or(&n.product, IX2500.name),
            revision: n.firmware.clone(),
        };
        let unnamed = n.firmware.is_empty().then(|| who.fields.clone());
        Ok(Ix2500 {
            _keep_alive: keep_alive(api.clone()),
            api,
            ep,
            id: id.clone(),
            key,
            lid,
            device,
            unnamed,
            button: None,
            last: None,
            job_open: false,
        })
    }

    pub(crate) fn device(&self) -> &Inquiry {
        &self.device
    }

    pub(crate) fn unnamed(&self) -> Option<&str> {
        self.unnamed.as_deref()
    }

    /// A session-bound call; a session the scanner dropped (401) is opened again once.
    async fn renewed<T, F, Fut>(&self, call: F) -> Result<T, Error>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = Result<T, Error>>,
    {
        match call().await {
            Err(Error::Rejected(why)) if why.contains("HTTP 401") => {
                self.api.open_session(&self.key).await?;
                call().await
            }
            other => other,
        }
    }

    /// The hardware status as the iX1600's status reads (section 5.2): byte 14 bit 0x20 is the
    /// continuous feed here, not the button, so it is cleared; byte 4 bit 0x01 is set once for a
    /// rising Scan button bit (0x01 or the long press 0x20, section 13.2); the first reading is
    /// only the baseline.
    pub(crate) async fn status(&mut self) -> Result<Status, Error> {
        let now = tokio::time::Instant::now();
        if let Some((at, hw)) = &self.last
            && now.duration_since(*at) < STATUS_EVERY
        {
            let mut hw = hw.clone();
            hw[4] &= !0x01; // a press is told once
            return Ok(Status(hw));
        }
        let mut hw = self.renewed(|| self.api.hardware_status()).await?;
        let pressed = api::button_bits(&hw);
        let rising = self.button.is_some_and(|before| !before) && pressed;
        self.button = Some(pressed);
        hw[14] &= !0x20;
        hw[4] &= !0x21;
        if rising {
            hw[4] |= 0x01;
        }
        self.last = Some((now, hw.clone()));
        Ok(Status(hw))
    }

    /// The page counters are in the EEPROM in a layout not described yet (section 5.1).
    pub(crate) fn read_counters(&self) -> Error {
        Error::NotSupported {
            model: IX2500.name,
            what: "page counters",
        }
    }

    /// Ends the session.
    pub(crate) async fn close(self) -> Result<(), Error> {
        self.api.close_session().await
    }

    /// Ends a job a dropped scan left open.
    pub(crate) async fn release(&mut self) -> Result<(), Error> {
        if !self.job_open {
            return Ok(());
        }
        let a = self.api.clone();
        // a session the scanner dropped meanwhile is opened again: the status answers without one
        self.renewed(|| is_registered(&a)).await?;
        // what the job had not begun yet is refused; an end that did not arrive is tried again
        if let Err(e @ (Error::Timeout(_) | Error::Unreachable(_))) = end_job(&a).await {
            return Err(e);
        }
        a.unlock(api::LOCK_SCAN).await?;
        self.job_open = false;
        Ok(())
    }

    /// One scan job (sections 8 to 11): lock, task, begin, the pages, then images delete, end
    /// and unlock, each tried even when an earlier one failed. Pages go to `on_page` as they
    /// arrive. An empty feeder at the start is [`Error::FeederEmpty`], another computer selected
    /// on the panel [`Error::NotSelected`].
    pub(crate) async fn scan_until(
        &mut self,
        settings: ScanSettings,
        stop: &Stop,
        on_page: &mut (dyn FnMut(Page) + Send),
    ) -> Result<(), Error> {
        let _ = self.release().await; // an earlier scan future was dropped
        let a = self.api.clone();
        let hw = self.renewed(|| a.hardware_status()).await?;
        if api::locked(&hw) && api::panel_host(&hw).is_some_and(|h| h != self.lid) {
            return Err(Error::Busy);
        }
        // a session-bound call first: a session the scanner dropped is opened again here, and a
        // registration it lost is made again
        if !self.renewed(|| is_registered(&a)).await? {
            register(&a, &self.ep, &self.id).await?;
        }
        if stop.asked() {
            return Err(Error::Cancelled);
        }
        self.job_open = true;
        let lock = a
            .post(api::LOCK, &api::lock(&a.lid, api::LOCK_SCAN, &now_text()))
            .await;
        match lock {
            Ok(r) => match Api::json(r) {
                Ok(_) => {}
                // section 8.2: the scan lock is refused while another computer is selected
                Err(p) if p.error_code == Some(api::NOT_PERMITTED) => {
                    self.job_open = false;
                    return Err(Error::NotSelected);
                }
                Err(p) => {
                    self.job_open = false;
                    return Err(rejected("scan lock", &p));
                }
            },
            Err(e) => {
                // the request may have reached the scanner: release what it may have taken
                self.job_open = a.unlock(api::LOCK_SCAN).await.is_err();
                return Err(e);
            }
        }
        let mut job = Job {
            api: &a,
            settings,
            stop,
            began: false,
            pages: 0,
        };
        let result = job.run(on_page).await;
        let mut cleanup: Option<Error> = None;
        if job.began {
            if result.is_err() && !matches!(result, Err(Error::Cancelled)) {
                let _ = a
                    .call_post(
                        "notify",
                        api::CONTROL,
                        &api::notify(&a.lid, api::NOTIFY_FATAL, job.pages),
                    )
                    .await;
            }
            if let Err(e) = end_job(&a).await {
                cleanup.get_or_insert(e);
            }
        }
        match a.unlock(api::LOCK_SCAN).await {
            Ok(()) => self.job_open = false,
            Err(e) => {
                cleanup.get_or_insert(e);
            }
        }
        result?;
        cleanup.map_or(Ok(()), Err)
    }
}

/// Deletes the images of a job and ends it, the second also when the first failed; the first
/// error.
async fn end_job(a: &Api) -> Result<(), Error> {
    let deleted = a
        .call_post(
            "images delete",
            api::IMAGES_POST,
            &api::images_delete(&a.lid),
        )
        .await;
    let ended = a.call_post("end", api::CONTROL, &api::end(&a.lid)).await;
    deleted.and(ended).map(drop)
}

/// One scan job's progress.
struct Job<'a> {
    api: &'a Api,
    settings: ScanSettings,
    stop: &'a Stop,
    began: bool,
    pages: u32,
}

fn sense_error(s: lectoscan_proto::scsi::Sense, first: bool) -> Error {
    if s.is_feeder_empty() && first {
        Error::FeederEmpty
    } else {
        Error::Scanner(s)
    }
}

impl Job<'_> {
    /// The job, to the end of the stack once it began, also when `stop` is asked for: the scanner
    /// feeds by itself. It has a command to cancel, but nobody knows yet what that has to look like.
    async fn run(&mut self, on_page: &mut (dyn FnMut(Page) + Send)) -> Result<(), Error> {
        let a = self.api;
        let duplex = self.settings.duplex;
        // section 9.1, step 3: the official client reads this before the first batch
        let _ = a.get(api::DEVICE_INFO, api::DEVICE_INFO_BEFORE_SCAN).await;
        let task = api::task(&api::TaskSettings {
            duplex,
            dpi: IX2500.nearest_dpi(self.settings.dpi),
            double_feed: self.settings.double_feed,
        });
        a.call_post("scan task", api::TASK, &api::task_register(&a.lid, task))
            .await?;
        if self.stop.asked() {
            return Err(Error::Cancelled);
        }
        let begun = a.post(api::CONTROL, &api::begin(&a.lid)).await;
        // a begin that may have reached the scanner counts as started for the cleanup
        self.began = true;
        let v = Api::json(begun?).map_err(|p| rejected("scan start", &p))?;
        match api::detected(v.get("detected")) {
            Detected::Success => {}
            Detected::Sense(s) => return Err(sense_error(s, true)),
            Detected::Other(t) => {
                return Err(Error::Protocol(format!("scan start: detected {t:?}")));
            }
        }
        self.stop.set_runs_out();
        let step = if duplex { 2 } else { 1 };
        let mut block = 1u32;
        let mut idle = 0u32;
        loop {
            // none comes any more; what it scanned ahead is fetched (see `Stop::runs_out`)
            if self.stop.asked() && idle > IDLE_CANCELLED {
                return Err(Error::Cancelled);
            }
            if block > api::LAST_BLOCK {
                return Err(Error::Protocol(format!(
                    "no end of the scan after {} image blocks",
                    api::LAST_BLOCK
                )));
            }
            let entries = self.info(block).await?;
            let has_front = entries.iter().any(|e| e.side == Some(Side::Front));
            let mut consumed = false;
            let mut end = false;
            for e in &entries {
                end |= e.end_of_scan;
                match &e.detected {
                    Detected::Success => {}
                    // section 9.2: the hopper-empty sense on the end-of-scan entry ends the batch
                    Detected::Sense(s) if e.end_of_scan && s.is_feeder_empty() => {
                        consumed = true;
                        continue;
                    }
                    Detected::Sense(s) => return Err(sense_error(*s, self.pages == 0)),
                    Detected::Other(t) => {
                        return Err(Error::Protocol(format!("page: detected {t:?}")));
                    }
                }
                let Some(side) = e.side else {
                    consumed |= e.end_of_scan;
                    continue;
                };
                if e.blank {
                    consumed = true;
                    continue;
                }
                if e.data_size == Some(0) && !e.end_of_scan {
                    continue; // not ready yet: asked again
                }
                consumed = true;
                let fetch = if duplex && side == Side::Back && has_front {
                    block + 1
                } else {
                    block
                };
                let r = a.get(api::IMAGES, &api::image_query(&a.lid, fetch)).await?;
                if r.status != 200 {
                    if e.end_of_scan {
                        continue;
                    }
                    return Err(rejected("page", &Problem::parse(r.status, &r.body)));
                }
                if r.body.is_empty() && e.end_of_scan {
                    continue;
                }
                let (width, height) = lectoscan_proto::image::jpeg_size(&r.body)
                    .ok_or_else(|| Error::Protocol(format!("page {fetch}: no JPEG")))?;
                let sheet = if duplex { fetch.div_ceil(2) } else { fetch };
                self.pages += 1;
                self.stop.heard();
                on_page(Page {
                    side,
                    sheet,
                    jpeg: r.body,
                    width,
                    height,
                });
            }
            if end {
                return Ok(());
            }
            if consumed {
                block += step;
                idle = 0;
            } else {
                idle += 1;
                if idle > MAX_IDLE {
                    return Err(Error::Timeout(crate::Step::ApiReply));
                }
                tokio::time::sleep(IDLE_PAUSE).await;
            }
        }
    }

    /// `images/info` for `block`; "not ready" (500, error code 1) is asked again up to three
    /// times (section 9.2, step 1).
    async fn info(&self, block: u32) -> Result<Vec<api::SideInfo>, Error> {
        let a = self.api;
        let query = api::images_info_query(&a.lid, self.settings.duplex, block);
        let mut tries = 0;
        loop {
            match Api::json(a.get(api::IMAGES_INFO, &query).await?) {
                Ok(v) => {
                    return api::parse_images_info(&v)
                        .ok_or_else(|| Error::Protocol(format!("page info {block}: no metadata")));
                }
                Err(p) if p.error_code == Some(api::CODE_ONE) && tries < INFO_RETRIES => {
                    tries += 1;
                    tokio::time::sleep(IDLE_PAUSE).await;
                }
                Err(p) => return Err(rejected("page info", &p)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(user_id: &str, prof: &str) -> Identity {
        Identity {
            host_id: [1; 8],
            host_mac: [2, 0, 0, 0, 0, 1],
            host_port: 55265,
            user_id: user_id.into(),
            prof_id: prof.into(),
        }
    }

    #[test]
    fn local_id_from_the_identity() {
        let id = identity(
            "e4b392ab509c48098959c1d9b3ac0187",
            "0123456789abcdef0123456789abcdef",
        );
        assert_eq!(
            api::upper_hex(&local_id(&id)),
            "E4B392AB509C48098959C1D9B3AC0187"
        );
        assert_eq!(prof_id(&id), "0123456789abcdef0123456789abcdef");
        // a borrowed identity with other IDs still gives stable ones of the right shape
        let other = identity("u1", "p1");
        assert_eq!(local_id(&other), local_id(&identity("u1", "x")));
        assert_ne!(local_id(&other), [0; 16]);
        assert_eq!(prof_id(&other).len(), 32);
        assert!(
            prof_id(&other)
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
    }

    #[test]
    fn the_approval_response_matches_snapctls_vector() {
        // snapctl src/api/auth.rs challenge_response_vector
        assert_eq!(
            approval_response(&[0x11; 16], "000102030405060708090a0b0c0d0e0f").unwrap(),
            "100f35773aa1284722d40312bc8de27edaf2da80097e108a2c38f64252120324"
        );
        assert_eq!(
            approval_response(&[0x11; 16], "ab").unwrap(),
            "ee561ad2d3ba1517679a07500784b320d147ed469b960077375a33fe318f6bf4"
        );
        assert!(approval_response(&[0x11; 16], "xyz").is_err());
    }

    #[tokio::test]
    async fn a_pinned_connection_refuses_another_key_in_the_handshake() {
        use crate::fake::ix2500::CERTIFICATES;
        let (ep, h) = crate::fake::FakeScanner::start_as(crate::fake::FakeModel::Ix2500).await;
        let pin_a = pin_of(CERTIFICATES[0]).unwrap();
        let req = Request {
            method: "GET",
            path: api::DEVICE_INFO,
            query: api::DEVICE_INFO_QUERY,
            token: None,
            body: None,
        };
        let (r, seen) = http::send(addr(&ep), PinPolicy::Pinned(pin_a), &req)
            .await
            .unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(seen.cert.as_deref(), Some(CERTIFICATES[0]));
        h.ix2500_certificate(1);
        let before = h.ix2500_calls().len();
        match http::send(addr(&ep), PinPolicy::Pinned(pin_a), &req).await {
            Err(Error::CertificateChanged { pinned, presented }) => {
                assert_eq!(pinned, api::lower_hex(&pin_a));
                assert_eq!(presented, api::lower_hex(&pin_of(CERTIFICATES[1]).unwrap()));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            h.ix2500_calls().len(),
            before,
            "no request reached the scanner"
        );
        // capturing (identify, pairing) takes any key and shows it
        let (_, seen) = http::send(addr(&ep), PinPolicy::Capture, &req)
            .await
            .unwrap();
        assert_eq!(seen.cert.as_deref(), Some(CERTIFICATES[1]));
    }

    #[test]
    fn the_test_certificates_have_their_openssl_pins() {
        use crate::fake::ix2500::CERTIFICATES;
        // `openssl x509 -pubkey | openssl pkey -pubin -outform DER | sha256sum`
        assert_eq!(
            api::lower_hex(&pin_of(CERTIFICATES[1]).unwrap()),
            "50411594e28c0a05c547f4fc0ec5379a56a0407302b49c9a06fbafb9c40ac207"
        );
        assert_ne!(cert_hash(CERTIFICATES[0]), pin_of(CERTIFICATES[0]).unwrap());
    }

    #[test]
    fn names_for_the_registration() {
        assert_eq!(mac_text([2, 0, 0, 0, 0xab, 1]), "02:00:00:00:ab:01");
        let n = computer_name();
        assert!(!n.is_empty() && n.len() <= 32 && n.chars().all(|c| c.is_ascii_graphic()));
    }
}
