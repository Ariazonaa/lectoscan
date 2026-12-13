//! The user's messages for errors from the lower crates: `onyxscan-net` speaks plain English for
//! logs and the command-line tool, the app shows each error the user can meet in the active
//! language. Detail text a variant carries (an address, a code, a reason) goes into a
//! placeholder.

use onyxscan_net::{Error, Step};
use onyxscan_proto::users::ListError;

use crate::i18n::{Lang, language, text, text_f};

/// The message for a scanner error in the active language.
pub fn net_error(e: &Error) -> String {
    net_error_in(language(), e)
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
            } else if sense.is_feeder_empty() {
                t("net.feeder_empty")
            } else {
                t("net.scanner_error")
            };
            let code = format!("{}/{:02x}/{:02x}", sense.key, sense.asc, sense.ascq);
            tf("net.sense", &[("text", &what), ("code", &code)])
        }
        Error::Protocol(detail) => tf("net.protocol", &[("detail", detail)]),
        Error::ListRejected(code) => tf("net.list_rejected", &[("code", &format!("{code:08x}"))]),
        Error::List(detail) => tf("net.list", &[("detail", detail)]),
        Error::UserList(l) => tf("net.list", &[("detail", &list_error(lang, l))]),
        Error::Backup(detail) => tf("net.backup", &[("detail", detail)]),
        Error::Identity(detail) => tf("net.identity", &[("detail", detail)]),
    }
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
        ListError::InvalidProfile(why) => {
            text_f(lang, "net.list_error.invalid_profile", &[("detail", why)])
        }
    }
}
