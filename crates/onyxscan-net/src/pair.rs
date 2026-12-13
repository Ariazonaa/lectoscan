//! Pairing: adds Onyxscan as its own user (and, once that user is selected on the panel, its
//! profile) to the scanner's list, as ScanSnap Home does it; writes several Onyxscan profiles for
//! the panel the same way; reads the profile selected on the panel.
//!
//! Sequence: 0x13 → 0x0100 (backup) → 0x12 → 0x11 flag 5 → 0x0100 → 0x0110 → 0x0100, then always
//! 0x12 → 0x11 flag 0. Without that finish the panel stays on "Wird verarbeitet".

use std::net::Ipv4Addr;

use onyxscan_proto::control::{
    CMD_HELLO, CMD_JSON, CMD_NAME, CMD_REGISTER, Registration, SUB_PROFILES, SUB_SET_USERS,
    SUB_USERS, json_call, json_reply, pairing_body, registration_body, registration_ok,
    reply_error,
};
use onyxscan_proto::users::{
    ListError, OwnUser, PanelProfile, SelectedProfile, build_list, build_panel_list,
    parse_selected_profile, selected_host,
};
use serde_json::Value;

use crate::error::Step;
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
        .ok_or(Error::Timeout(Step::UserListReply))?;
    if let Some(code) = reply_error(&reply) {
        return Err(Error::Rejected(format!(
            "reading the user list (code {code:08x})"
        )));
    }
    let raw = json_reply(&reply).ok_or_else(|| Error::List("reply without JSON".into()))?;
    let text = String::from_utf8(raw.to_vec()).map_err(|_| Error::List("not UTF-8".into()))?;
    let value = serde_json::from_str(&text).map_err(|e| Error::List(format!("not JSON: {e}")))?;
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

/// Builds the list to write from the current one; called for the dry run and inside the pairing
/// state. `Sync`, so the futures stay `Send` (the app runs them on its runtime).
type Build<'a> = &'a (dyn Fn(&Value, &OwnUser) -> Result<String, Error> + Sync);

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
    let build = |cur: &Value, me: &OwnUser| build_list(cur, me, None).map_err(Error::UserList);
    write_list(ep, id, on_backup, &build).await
}

/// Pairs like [`pair`], but when Onyxscan is the user selected on the panel its profiles become
/// `profiles` (as [`write_profiles`] writes them) instead of the single one; otherwise only the
/// user entry is written, as [`pair`] does. `profiles` must not be empty.
pub async fn pair_with_profiles(
    ep: Endpoint,
    id: &Identity,
    profiles: &[PanelProfile],
    on_backup: impl FnOnce(&str) -> Result<(), Error>,
) -> Result<PairReport, Error> {
    let build = |cur: &Value, me: &OwnUser| {
        if selected_host(cur) == Some(me.host_id_hex) {
            build_panel_list(cur, me, profiles, None).map_err(list_error)
        } else {
            build_list(cur, me, None).map_err(Error::UserList)
        }
    };
    write_list(ep, id, on_backup, &build).await
}

/// `NotSelected` from the list builder is the same situation as the scanner's `fffffff9`.
fn list_error(e: ListError) -> Error {
    match e {
        ListError::NotSelected => Error::NotSelected,
        e => Error::UserList(e),
    }
}

/// Writes `profiles` as Onyxscan's profiles on the panel, in this order, in place of the ones
/// written before; everything else on the scanner stays as it is. Onyxscan must be the user
/// selected on the panel ([`Error::NotSelected`] otherwise, before anything is written). Backup,
/// pairing state and its finish as in [`pair`]; `profile_written` in the report is always true.
pub async fn write_profiles(
    ep: Endpoint,
    id: &Identity,
    profiles: &[PanelProfile],
    on_backup: impl FnOnce(&str) -> Result<(), Error>,
) -> Result<PairReport, Error> {
    let build =
        |cur: &Value, me: &OwnUser| build_panel_list(cur, me, profiles, None).map_err(list_error);
    write_list(ep, id, on_backup, &build).await
}

/// The profile selected on the panel (0x0200), as ScanSnap Home reads it right after the panel's
/// Scan button was pressed. `None` when the scanner names no profile. Read only.
pub async fn selected_profile(
    ep: Endpoint,
    id: &Identity,
) -> Result<Option<SelectedProfile>, Error> {
    let mac = id.host_mac;
    ctl(&ep, mac, CMD_NAME, &[], [0; 4]).await?;
    let reply = ctl(&ep, mac, CMD_JSON, &json_call(SUB_PROFILES, None), [0; 4])
        .await?
        .ok_or(Error::Timeout(Step::ProfileReply))?;
    if let Some(code) = reply_error(&reply) {
        return Err(Error::Rejected(format!(
            "reading the selected profile (code {code:08x})"
        )));
    }
    let raw = json_reply(&reply).ok_or_else(|| Error::List("reply without JSON".into()))?;
    let value: Value =
        serde_json::from_slice(raw).map_err(|e| Error::List(format!("not JSON: {e}")))?;
    parse_selected_profile(&value).map_err(Error::UserList)
}

/// Backup, dry run, pairing state, write, finish, read back: what [`pair`] and
/// [`write_profiles`] share.
async fn write_list(
    ep: Endpoint,
    id: &Identity,
    on_backup: impl FnOnce(&str) -> Result<(), Error>,
    build: Build<'_>,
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
    build(&backup, &me)?;
    on_backup(&backup_json)?;

    let _ = ctl_within(&ep, mac, CMD_HELLO, &[], HELLO_EXTRA, QUICK_T).await;
    let guard = FinishGuard(Some((ep, id.clone(), host_ip)));
    let result = pair_inner(&ep, id, host_ip, build).await;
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

/// Everything inside the pairing state; returns whether our user was the selected one (so our
/// profiles were written) and the list sent.
async fn pair_inner(
    ep: &Endpoint,
    id: &Identity,
    host_ip: Ipv4Addr,
    build: Build<'_>,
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
    .ok_or(Error::Timeout(Step::PairingReply))?;
    if !registration_ok(&reply) {
        return Err(Error::Rejected(format!(
            "pairing not accepted (code {:08x})",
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
    let json = build(&current, &me)?;
    let reply = ctl_within(
        ep,
        mac,
        CMD_JSON,
        &json_call(SUB_SET_USERS, Some(&json)),
        [0; 4],
        CMD_T,
    )
    .await?
    .ok_or(Error::Timeout(Step::WriteListReply))?;
    if let Some(code) = reply_error(&reply) {
        return Err(Error::ListRejected(code));
    }
    let _ = read_list(ep, mac).await; // as ScanSnap Home; the result is not needed
    Ok((profile_written, json))
}
