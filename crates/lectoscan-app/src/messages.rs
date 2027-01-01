//! The user's messages for errors from the lower crates: `lectoscan-net` speaks plain English for
//! logs and the command-line tool, the app shows each error the user can meet in the active
//! language. Detail text a variant carries (an address, a code, a reason) goes into a
//! placeholder.

use lectoscan_net::{Error, Step};
use lectoscan_proto::users::ListError;

use crate::i18n::{Lang, language, text, text_f};

/// The message for a scanner error in the active language.
pub fn net_error(e: &Error) -> String {
    net_error_in(language(), e)
}

/// The message for an error that stopped a scan after some pages had arrived, in the active
/// language: as [`net_error`], but a double feed says that the pages so far are kept (after an
/// overlap the scanner reported in its status, those of the last sheet too), and so does a
/// cancelled scan.
pub fn net_error_after_pages(e: &Error) -> String {
    net_error_after_pages_in(language(), e)
}

/// [`net_error_after_pages`] in `lang`.
pub fn net_error_after_pages_in(lang: Lang, e: &Error) -> String {
    match e {
        Error::Scanner(sense) if sense.is_double_feed() => text_f(
            lang,
            "net.sense",
            &[
                ("text", &text(lang, "net.double_feed_kept")),
                ("code", &sense_code(sense)),
            ],
        ),
        Error::Overlap { code } => text_f(
            lang,
            "net.status_code",
            &[
                ("text", &text(lang, "net.overlap_kept")),
                ("code", &format!("{code:02x}")),
            ],
        ),
        Error::Cancelled => text(lang, "scan.cancelled_kept"),
        _ => net_error_in(lang, e),
    }
}

fn sense_code(sense: &lectoscan_proto::scsi::Sense) -> String {
    format!("{}/{:02x}/{:02x}", sense.key, sense.asc, sense.ascq)
}

/// The message for a scanner error in `lang`.
pub fn net_error_in(lang: Lang, e: &Error) -> String {
    let t = |key: &str| text(lang, key);
    let tf = |key: &str, args: &[(&str, &str)]| text_f(lang, key, args);
    match e {
        Error::Timeout(step) => tf("net.timeout", &[("step", &step_text(lang, *step))]),
        Error::Unreachable(io) => tf("net.unreachable", &[("error", &io.to_string())]),
        Error::Busy => t("net.busy"),
        Error::NotSelected => t("net.not_selected"),
        Error::Rejected(detail) => tf("net.rejected", &[("detail", detail)]),
        Error::FeederEmpty => t("net.feeder_empty"),
        Error::Cancelled => t("scan.cancelled"),
        Error::Partial { pages, cause } if !pages.is_empty() && is_double_feed(cause) => {
            net_error_after_pages_in(lang, cause)
        }
        Error::Partial { pages, cause } => tf(
            "net.partial",
            &[
                ("count", &pages.len().to_string()),
                ("cause", &net_error_in(lang, cause)),
            ],
        ),
        Error::Scanner(sense) => {
            let what = if sense.is_paper_jam() {
                t("net.paper_jam")
            } else if sense.is_cover_open() {
                t("net.cover_open")
            } else if sense.is_double_feed() {
                t("net.double_feed")
            } else if sense.is_feeder_empty() {
                t("net.feeder_empty")
            } else if sense.is_stopped() {
                t("net.stopped")
            } else if sense.is_not_ready() {
                t("net.not_ready")
            } else if sense.is_wifi_on() {
                t("net.wifi_on")
            } else if sense.is_fault() {
                t("net.fault")
            } else {
                t("net.scanner_error")
            };
            tf(
                "net.sense",
                &[("text", &what), ("code", &sense_code(sense))],
            )
        }
        Error::Overlap { code } => tf(
            "net.status_code",
            &[
                ("text", &t("net.overlap")),
                ("code", &format!("{code:02x}")),
            ],
        ),
        Error::Protocol(detail) => tf("net.protocol", &[("detail", detail)]),
        Error::ListRejected(code) => tf("net.list_rejected", &[("code", &format!("{code:08x}"))]),
        Error::FolderRefused(code) => tf("net.folder_refused", &[("code", &format!("{code:08x}"))]),
        Error::List(detail) => tf("net.list", &[("detail", detail)]),
        Error::UserList(l) => tf("net.list", &[("detail", &list_error(lang, l))]),
        Error::Backup(detail) => tf("net.backup", &[("detail", detail)]),
        Error::Identity(detail) => tf("net.identity", &[("detail", detail)]),
        Error::NotPaired => t("net.not_paired"),
        Error::CertificateChanged { .. } => t("net.certificate_changed"),
        Error::ApprovalDenied => t("net.approval_denied"),
        Error::ApprovalExpired => t("net.approval_expired"),
        Error::Password { entered: false } => t("net.password_default"),
        Error::Password { entered: true } => t("net.password_entered"),
        Error::HostNotRegistered => t("net.host_not_registered"),
        Error::NotSupported { model, what } => {
            let what = match *what {
                "page counters" => t("net.unsupported.page_counters"),
                "profiles on the panel" => t("net.unsupported.panel_profiles"),
                "saving to a network folder" => t("net.unsupported.network_folder"),
                "renaming on the panel" => t("net.unsupported.rename"),
                "a scanner password" => t("net.unsupported.password"),
                other => other.to_owned(),
            };
            tf("net.not_supported", &[("model", model), ("what", &what)])
        }
        Error::NoHostId => t("net.no_host_id"),
    }
}

fn is_double_feed(e: &Error) -> bool {
    matches!(e, Error::Scanner(sense) if sense.is_double_feed())
        || matches!(e, Error::Overlap { .. })
}

fn step_text(lang: Lang, step: Step) -> String {
    let t = |key: &str| text(lang, key);
    match step {
        Step::Connect => t("net.step.connect"),
        Step::Greeting => t("net.step.greeting"),
        Step::SendControl => t("net.step.send_control"),
        Step::SendScsi => t("net.step.send_scsi"),
        Step::ScsiReply => t("net.step.scsi_reply"),
        Step::UserListReply => t("net.step.user_list_reply"),
        Step::PairingReply => t("net.step.pairing_reply"),
        Step::WriteListReply => t("net.step.write_list_reply"),
        Step::ProfileReply => t("net.step.profile_reply"),
        Step::CloseSession => t("net.step.close_session"),
        Step::ApiReply => t("net.step.api_reply"),
    }
}

fn list_error(lang: Lang, e: &ListError) -> String {
    let t = |key: &str| text(lang, key);
    match e {
        ListError::MissingConnUser => t("net.list_error.missing_users"),
        ListError::MissingSelect => t("net.list_error.missing_select"),
        ListError::MissingProfiles => t("net.list_error.missing_profiles"),
        ListError::ForeignHost => t("net.list_error.foreign_host"),
        ListError::ForeignProfile => t("net.list_error.foreign_profile"),
        ListError::Unsafe(field) => text_f(lang, "net.list_error.unsafe", &[("field", field)]),
        ListError::NotSelected => t("net.list_error.not_selected"),
        ListError::NotOldName => t("net.list_error.not_old_name"),
        ListError::InvalidProfile(why) => {
            text_f(lang, "net.list_error.invalid_profile", &[("detail", why)])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fault_in_the_scanner_says_what_to_do() {
        let of = |key| {
            net_error_in(
                Lang::En,
                &Error::Scanner(lectoscan_proto::scsi::Sense {
                    key,
                    asc: 0x80,
                    ascq: 0x06,
                    eom: false,
                    info: 0,
                }),
            )
        };
        assert!(of(4).contains("switch it off and on"), "{}", of(4));
        assert!(of(4).ends_with("(sense 4/80/06)"), "{}", of(4));
        assert!(of(5).starts_with("Scanner reports an error"), "{}", of(5));
    }
}
