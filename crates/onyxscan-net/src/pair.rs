//! Pairing: adds Onyxscan as its own user (and, once that user is selected on the panel, its
//! profile) to the scanner's list, as ScanSnap Home does it.
//!
//! Sequence: 0x13 → 0x0100 (backup) → 0x12 → 0x11 flag 5 → 0x0100 → 0x0110 → 0x0100, then always
//! 0x12 → 0x11 flag 0. Without that finish the panel stays on "Wird verarbeitet".

use std::net::Ipv4Addr;

use onyxscan_proto::control::{
    CMD_HELLO, CMD_JSON, CMD_NAME, CMD_REGISTER, Registration, SUB_SET_USERS, SUB_USERS, json_call,
    json_reply, pairing_body, registration_body, registration_ok, reply_error,
};
use onyxscan_proto::users::{OwnUser, build_list, selected_host};
use serde_json::Value;

use crate::session::{CMD_T, QUICK_T, ctl, ctl_within, local_ip, registration_time};
use crate::{Endpoint, Error, Identity};

/// What pairing did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairReport {
    /// The list as read before pairing (also handed to `on_backup`).
    pub backup_json: String,
    /// Whether our profile was written (only when Onyxscan is the selected user).
    pub profile_written: bool,
    /// Users in the list afterwards.
    pub users: usize,
    /// Profiles of the selected user afterwards.
    pub profiles: usize,
    /// Whether the list could be read back after writing; if not, the counts are those of the
    /// list that was written.
    pub read_back: bool,
}

const HELLO_EXTRA: [u8; 4] = [0, 0, 0, 1];

fn registration(id: &Identity, host_ip: Ipv4Addr) -> Registration {
    let (local_time, tz_bias_s) = registration_time();
    Registration {
        host_ip,
        host_port: id.host_port,
        host_id: id.host_id,
        local_time,
        tz_bias_s,
    }
}

async fn read_list(ep: &Endpoint, mac: [u8; 6]) -> Result<(String, Value), Error> {
    let reply = ctl(ep, mac, CMD_JSON, &json_call(SUB_USERS, None), [0; 4])
        .await?
        .ok_or(Error::Timeout("Antwort auf die Benutzerliste"))?;
    if let Some(code) = reply_error(&reply) {
        return Err(Error::Rejected(format!(
            "Benutzerliste lesen (Code {code:08x})"
        )));
    }
    let raw = json_reply(&reply).ok_or_else(|| Error::List("Antwort ohne JSON".into()))?;
    let text = String::from_utf8(raw.to_vec()).map_err(|_| Error::List("kein UTF-8".into()))?;
    let value = serde_json::from_str(&text).map_err(|e| Error::List(format!("kein JSON: {e}")))?;
    Ok((text, value))
}

/// Reads the scanner's user list (users and the selected user's profiles) as JSON text.
/// Read only: no registration, nothing is written.
pub async fn read_users(ep: Endpoint, id: &Identity) -> Result<String, Error> {
    ctl(&ep, id.host_mac, CMD_NAME, &[], [0; 4]).await?;
    Ok(read_list(&ep, id.host_mac).await?.0)
}

/// Ends the pairing state: 0x12, then 0x11 with flag 0. Errors are ignored; this is best effort.
async fn finish(ep: Endpoint, id: Identity, host_ip: Ipv4Addr) {
    let mac = id.host_mac;
    let _ = ctl_within(&ep, mac, CMD_HELLO, &[], HELLO_EXTRA, QUICK_T).await;
    let body = registration_body(&registration(&id, host_ip));
    let _ = ctl(&ep, mac, CMD_REGISTER, &body, [0; 4]).await;
}

/// Runs `finish` when dropped unless disarmed, so a cancelled pairing still leaves the state.
struct FinishGuard(Option<(Endpoint, Identity, Ipv4Addr)>);

impl FinishGuard {
    /// Runs the finish and disarms only after it has completed; if this future is dropped while
    /// finishing, `Drop` starts the finish again.
    async fn finish_now(mut self) {
        if let Some((ep, id, ip)) = self.0.clone() {
            finish(ep, id, ip).await;
            self.0 = None;
        }
    }
}

impl Drop for FinishGuard {
    fn drop(&mut self) {
        if let Some((ep, id, ip)) = self.0.take()
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            rt.spawn(finish(ep, id, ip));
        }
    }
}

/// Pairs Onyxscan. `on_backup` gets the current list before anything changes and must store it;
/// if it fails, pairing does not start. The pairing state is always finished after an error. If
/// this future is dropped, the finish is spawned on the current tokio runtime, which must keep
/// running for about a second; otherwise the panel stays on "Wird verarbeitet" until the next
/// pairing or a power cycle. Callers that can should await the future to the end (the CLI does).
pub async fn pair(
    ep: Endpoint,
    id: &Identity,
    on_backup: impl FnOnce(&str) -> Result<(), Error>,
) -> Result<PairReport, Error> {
    let host_ip = local_ip(&ep)?;
    let mac = id.host_mac;
    ctl(&ep, mac, CMD_NAME, &[], [0; 4]).await?;
    let (backup_json, backup) = read_list(&ep, mac).await?;
    // Dry run on the current list: refuses a foreign identity (e.g. the borrowed ScanSnap Home one)
    // or a list without selection before the scanner enters the pairing state.
    let host_hex = id.host_id_hex();
    let me = OwnUser {
        host_id_hex: &host_hex,
        user_id: &id.user_id,
        prof_id: &id.prof_id,
        host_ip,
    };
    build_list(&backup, &me, None).map_err(|e| Error::List(e.to_string()))?;
    on_backup(&backup_json)?;

    let _ = ctl_within(&ep, mac, CMD_HELLO, &[], HELLO_EXTRA, QUICK_T).await;
    let guard = FinishGuard(Some((ep, id.clone(), host_ip)));
    let result = pair_inner(&ep, id, host_ip).await;
    guard.finish_now().await;
    let (profile_written, written) = result?;

    // The list is written; if reading it back fails now, report the counts of what was written.
    let (after, read_back) = match read_list(&ep, mac).await {
        Ok((_, after)) => (after, true),
        Err(_) => (serde_json::from_str(&written).unwrap_or_default(), false),
    };
    let count = |v: &Value| v.as_array().map_or(0, Vec::len);
    Ok(PairReport {
        backup_json,
        profile_written,
        users: count(&after["conn_user"]["users"]),
        profiles: count(&after["profiles"]),
        read_back,
    })
}

/// Everything inside the pairing state; returns whether our profile was written and the list sent.
async fn pair_inner(
    ep: &Endpoint,
    id: &Identity,
    host_ip: Ipv4Addr,
) -> Result<(bool, String), Error> {
    let mac = id.host_mac;
    let reply = ctl(
        ep,
        mac,
        CMD_REGISTER,
        &pairing_body(&registration(id, host_ip)),
        [0; 4],
    )
    .await?
    .ok_or(Error::Timeout("Antwort auf den Kopplungsstart"))?;
    if !registration_ok(&reply) {
        return Err(Error::Rejected(format!(
            "Kopplung nicht angenommen (Code {:08x})",
            reply_error(&reply).unwrap_or(0)
        )));
    }
    let (_, current) = read_list(ep, mac).await?;
    let host_hex = id.host_id_hex();
    let me = OwnUser {
        host_id_hex: &host_hex,
        user_id: &id.user_id,
        prof_id: &id.prof_id,
        host_ip,
    };
    let profile_written = selected_host(&current) == Some(host_hex.as_str());
    let json = build_list(&current, &me, None).map_err(|e| Error::List(e.to_string()))?;
    let reply = ctl_within(
        ep,
        mac,
        CMD_JSON,
        &json_call(SUB_SET_USERS, Some(&json)),
        [0; 4],
        CMD_T,
    )
    .await?
    .ok_or(Error::Timeout(
        "Antwort auf das Schreiben der Benutzerliste",
    ))?;
    if let Some(code) = reply_error(&reply) {
        return Err(Error::ListRejected(code));
    }
    let _ = read_list(ep, mac).await; // as ScanSnap Home; the result is not needed
    Ok((profile_written, json))
}
