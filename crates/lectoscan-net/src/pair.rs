//! Pairing: adds Lectoscan as its own user (and, once that user is selected on the panel, its
//! profile) to the scanner's list, as ScanSnap Home does it; writes several Lectoscan profiles for
//! the panel the same way; reads the profile selected on the panel.
//!
//! Sequence (iX1600): 0x13 → 0x0100 (backup) → 0x12 → 0x11 flag 5 → 0x0100 → 0x0110 → 0x0100, then
//! always 0x12 → 0x11 flag 0. Without that finish the panel stays on "Wird verarbeitet".
//!
//! iX1500 (scansnack `docs/protocol-ix1500.md`, "Pairing" and "Creating our own user and profile";
//! `control.py` `handshake`, `claim`, `finish_pairing`): 0x13 → 0x0100 (backup) → 0x30 → 0x12 →
//! 0x11 flag 5 → 0x0210 → 0x0100 → 0x0110 → 0x0210, then always 0x30 → 0x12 → 0x11 flag 0; JSON
//! calls with the exact JSON length. The model is told by the device name in the 0x13 reply.

use std::net::Ipv4Addr;
use std::time::Duration;

use lectoscan_proto::Model;
use lectoscan_proto::control::{
    CMD_HELLO, CMD_JSON, CMD_NAME, CMD_REGISTER, CMD_STATE, Registration, SUB_ANNOUNCE,
    SUB_PROFILES, SUB_SET_USERS, SUB_USERS, announce_json, call_error, device_name, json_call_with,
    json_reply, pairing_body, registration_body, registration_ok, reply_error,
};
use lectoscan_proto::model::{IX1600, JsonLength, Pairing};
use lectoscan_proto::network_folder::folder_refused;
use lectoscan_proto::users::{
    ListError, OwnUser, PanelProfile, SelectedProfile, backup_text, build_first_list, build_list,
    build_panel_list, build_renamed_list, has_no_users, nobody_selected, parse_selected_profile,
    selected_host,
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
    /// Whether our profile was written (only when Lectoscan is the selected user).
    pub profile_written: bool,
    /// Users in the list afterwards.
    pub users: usize,
    /// Profiles of the selected user afterwards.
    pub profiles: usize,
    /// Whether the list could be read back after writing; if not, the counts are those of the
    /// list that was written.
    pub read_back: bool,
}

/// Longest wait for the answer to a list with network folders: the scanner signs in to each
/// server before it answers.
const FOLDER_T: Duration = Duration::from_secs(45);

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

/// The device name call (0x13) every pairing call starts with; its reply tells the model (an
/// iX1600 when it names none Lectoscan knows).
async fn named_model(ep: &Endpoint, mac: [u8; 6]) -> Result<&'static Model, Error> {
    let reply = ctl(ep, mac, CMD_NAME, &[], [0; 4]).await?;
    Ok(reply
        .as_deref()
        .and_then(device_name)
        .and_then(|n| Model::by_name(&n))
        .unwrap_or(&IX1600))
}

async fn read_list(ep: &Endpoint, mac: [u8; 6], len: JsonLength) -> Result<(String, Value), Error> {
    let reply = ctl(
        ep,
        mac,
        CMD_JSON,
        &json_call_with(SUB_USERS, None, len),
        [0; 4],
    )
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
    let model = named_model(&ep, id.host_mac).await?;
    Ok(read_list(&ep, id.host_mac, model.json_length).await?.0)
}

/// Ends the pairing state: (iX1500: 0x30,) 0x12, then 0x11 with flag 0. Errors are ignored; this
/// is best effort.
async fn finish(ep: Endpoint, id: Identity, host_ip: Ipv4Addr, model: &'static Model) {
    let mac = id.host_mac;
    if model.pairing == Pairing::Ix1500 {
        let _ = ctl(&ep, mac, CMD_STATE, &[], [0; 4]).await;
    }
    let _ = ctl_within(&ep, mac, CMD_HELLO, &[], HELLO_EXTRA, QUICK_T).await;
    let body = registration_body(&registration(&id, host_ip));
    let _ = ctl(&ep, mac, CMD_REGISTER, &body, [0; 4]).await;
}

/// Runs `finish` when dropped unless disarmed, so a cancelled pairing still leaves the state.
struct FinishGuard(Option<(Endpoint, Identity, Ipv4Addr, &'static Model)>);

impl FinishGuard {
    /// Runs the finish and disarms only after it has completed; if this future is dropped while
    /// finishing, `Drop` starts the finish again.
    async fn finish_now(mut self) {
        if let Some((ep, id, ip, model)) = self.0.clone() {
            finish(ep, id, ip, model).await;
            self.0 = None;
        }
    }
}

impl Drop for FinishGuard {
    fn drop(&mut self) {
        if let Some((ep, id, ip, model)) = self.0.take()
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            rt.spawn(finish(ep, id, ip, model));
        }
    }
}

/// Builds the list to write from the current one; called for the dry run and inside the pairing
/// state. `Sync`, so the futures stay `Send` (the app runs them on its runtime).
type Build<'a> = &'a (dyn Fn(&Value, &OwnUser) -> Result<String, Error> + Sync);

/// Pairs Lectoscan. `on_backup` gets the current list before anything changes and must store it;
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
    write_list(ep, id, on_backup, &build, false, true).await
}

/// Pairs like [`pair`], but when Lectoscan is the user selected on the panel its profiles become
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
    write_list(ep, id, on_backup, &build, has_folder(profiles), true).await
}

/// Whether the scanner has to sign in to a shared folder while it takes `profiles`.
fn has_folder(profiles: &[PanelProfile]) -> bool {
    profiles.iter().any(|p| p.folder.is_some())
}

/// `NotSelected` from the list builder is the same situation as the scanner's `fffffff9`.
fn list_error(e: ListError) -> Error {
    match e {
        ListError::NotSelected => Error::NotSelected,
        e => Error::UserList(e),
    }
}

/// Writes `profiles` as Lectoscan's profiles on the panel, in this order, in place of the ones
/// written before; everything else on the scanner stays as it is. Lectoscan must be the user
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
    write_list(ep, id, on_backup, &build, has_folder(profiles), false).await
}

/// Shows our user, paired under the app's old name Onyxscan, as Lectoscan on the scanner (see
/// [`build_renamed_list`]); everything else on the scanner stays as it is. Only when the scanner
/// still shows the old name ([`ListError::NotOldName`] otherwise, before anything is written).
/// Backup, pairing state and its finish as in [`pair`].
pub async fn rename_user(
    ep: Endpoint,
    id: &Identity,
    on_backup: impl FnOnce(&str) -> Result<(), Error>,
) -> Result<PairReport, Error> {
    let build = |cur: &Value, me: &OwnUser| build_renamed_list(cur, me).map_err(Error::UserList);
    write_list(ep, id, on_backup, &build, false, false).await
}

/// The profile selected on the panel (0x0200), as ScanSnap Home reads it right after the panel's
/// Scan button was pressed. `None` when the scanner names no profile, and for models where the
/// call was never seen (iX1500: it is not sent there). Read only.
pub async fn selected_profile(
    ep: Endpoint,
    id: &Identity,
) -> Result<Option<SelectedProfile>, Error> {
    let mac = id.host_mac;
    let model = named_model(&ep, mac).await?;
    if !model.panel_choice {
        return Ok(None);
    }
    let call = json_call_with(SUB_PROFILES, None, model.json_length);
    let reply = ctl(&ep, mac, CMD_JSON, &call, [0; 4])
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
/// [`write_profiles`] share. `first`: an iX1500 whose list names no computers, or where nobody is
/// selected, gets one with ours and its profile (see [`build_first_list`]).
async fn write_list(
    ep: Endpoint,
    id: &Identity,
    on_backup: impl FnOnce(&str) -> Result<(), Error>,
    build: Build<'_>,
    folders: bool,
    first: bool,
) -> Result<PairReport, Error> {
    let host_ip = local_ip(&ep)?;
    let mac = id.host_mac;
    let model = named_model(&ep, mac).await?;
    if folders && !model.network_folder {
        return Err(Error::NotSupported {
            model: model.name,
            what: "saving to a network folder",
        });
    }
    let len = model.json_length;
    let (backup_json, backup) = read_list(&ep, mac, len).await?;
    // Dry run on the current list: refuses a foreign identity (e.g. the borrowed ScanSnap Home one)
    // or a list without selection before the scanner enters the pairing state.
    let host_hex = id.host_id_hex();
    let me = OwnUser {
        host_id_hex: &host_hex,
        user_id: &id.user_id,
        prof_id: &id.prof_id,
        host_ip,
    };
    let first = first && model.pairing == Pairing::Ix1500;
    let build = |cur: &Value, me: &OwnUser| {
        if first && (has_no_users(cur) || nobody_selected(cur)) {
            build_first_list(cur, me).map_err(Error::UserList)
        } else {
            build(cur, me)
        }
    };
    build(&backup, &me)?;
    // a backup file must not hold the account of a shared folder
    let backup_json = backup_text(&backup_json, &backup, &id.prof_id);
    on_backup(&backup_json)?;

    if model.pairing == Pairing::Ix1500 {
        let _ = ctl(&ep, mac, CMD_STATE, &[], [0; 4]).await;
    }
    let _ = ctl_within(&ep, mac, CMD_HELLO, &[], HELLO_EXTRA, QUICK_T).await;
    let guard = FinishGuard(Some((ep, id.clone(), host_ip, model)));
    let result = pair_inner(&ep, id, host_ip, model, &build, folders).await;
    guard.finish_now().await;
    let (profile_written, written) = result?;

    // The list is written; if reading it back fails now, report the counts of what was written.
    let (after, read_back) = match read_list(&ep, mac, len).await {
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
    model: &'static Model,
    build: Build<'_>,
    folders: bool,
) -> Result<(bool, String), Error> {
    let mac = id.host_mac;
    let len = model.json_length;
    // iX1500: 0x0210 after 0x11 flag 5 and after 0x0110 (scansnack control.py handshake, claim)
    let announce = || {
        json_call_with(
            SUB_ANNOUNCE,
            Some(&announce_json(&id.user_id, host_ip, id.host_port)),
            len,
        )
    };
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
    if model.pairing == Pairing::Ix1500 {
        ctl(ep, mac, CMD_JSON, &announce(), [0; 4]).await?;
    }
    let (_, current) = read_list(ep, mac, len).await?;
    let host_hex = id.host_id_hex();
    let me = OwnUser {
        host_id_hex: &host_hex,
        user_id: &id.user_id,
        prof_id: &id.prof_id,
        host_ip,
    };
    let json = build(&current, &me)?;
    // ours is in the list also when it was the first one, with nobody selected
    let profile_written =
        selected_host(&current) == Some(host_hex.as_str()) || has_no_users(&current);
    let reply = ctl_within(
        ep,
        mac,
        CMD_JSON,
        &json_call_with(SUB_SET_USERS, Some(&json), len),
        [0; 4],
        if folders { FOLDER_T } else { CMD_T },
    )
    .await?
    .ok_or(Error::Timeout(Step::WriteListReply))?;
    if folders
        && let Some(code) = [reply_error(&reply), call_error(&reply)]
            .into_iter()
            .flatten()
            .find(|&c| folder_refused(c))
    {
        return Err(Error::FolderRefused(code));
    }
    if let Some(code) = reply_error(&reply) {
        return Err(Error::ListRejected(code));
    }
    match model.pairing {
        // as ScanSnap Home; the result is not needed
        Pairing::Ix1600 => drop(read_list(ep, mac, len).await),
        Pairing::Ix1500 => drop(ctl(ep, mac, CMD_JSON, &announce(), [0; 4]).await),
    }
    Ok((profile_written, json))
}
