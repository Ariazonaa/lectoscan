use std::fmt;
use std::io;

use lectoscan_proto::scsi::Sense;
use lectoscan_proto::users::ListError;

/// Everything that can go wrong talking to the scanner.
///
/// The texts are plain English for logs and the command-line tool; the app shows its own
/// translated message for each variant.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// An operation did not finish in time; names what.
    #[error("timeout: {0}")]
    Timeout(Step),
    /// Connecting or talking to the scanner failed at socket level.
    #[error("scanner unreachable: {0}")]
    Unreachable(io::Error),
    /// The scanner did not accept our registration.
    #[error(
        "scanner is busy or does not answer the registration: quit ScanSnap Home and try again"
    )]
    Busy,
    /// Our host is not the one selected on the touch panel (registration error fffffff9).
    #[error("Lectoscan is not selected on the scanner: select the user \"Lectoscan\" on the panel")]
    NotSelected,
    /// The scanner refused a request.
    #[error("scanner refuses: {0}")]
    Rejected(String),
    /// No paper in the feeder.
    #[error("no paper in the feeder")]
    FeederEmpty,
    /// A scan stopped after at least one complete sheet; `pages` holds the sheets that are done.
    #[error("scan stopped after {} pages: {cause}", .pages.len())]
    Partial {
        /// Pages of the complete sheets.
        pages: Vec<crate::Page>,
        /// Why the scan stopped.
        cause: Box<Error>,
    },
    /// The scanner reported a SCSI error.
    #[error(
        "{} (sense {}/{:02x}/{:02x})",
        .0.description().unwrap_or("scanner reports an error"),
        .0.key,
        .0.asc,
        .0.ascq
    )]
    Scanner(Sense),
    /// Unexpected bytes or an unusable channel.
    #[error("protocol error: {0}")]
    Protocol(String),
    /// The scanner refused the user list (code from bytes 8..12 of its reply).
    #[error(
        "scanner refuses the user list (code {0:08x}); possible causes: too many users on the scanner, name too long"
    )]
    ListRejected(u32),
    /// The user list from the scanner is unusable (no JSON, not UTF-8).
    #[error("user list unusable: {0}")]
    List(String),
    /// The user list cannot be extended safely; nothing was written.
    #[error("user list unusable: {0}")]
    UserList(ListError),
    /// The backup of the user list could not be stored; nothing was changed.
    #[error("backup of the user list failed, nothing changed: {0}")]
    Backup(String),
    /// The identity file is missing or malformed.
    #[error("identity unusable: {0}")]
    Identity(String),
}

/// What took too long, for [`Error::Timeout`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Opening the TCP connection.
    Connect,
    /// The scanner's greeting after connecting.
    Greeting,
    /// Sending a control command.
    SendControl,
    /// Sending a SCSI command on the scan channel.
    SendScsi,
    /// The reply to a SCSI command.
    ScsiReply,
    /// The reply to reading the user list.
    UserListReply,
    /// The reply to the start of pairing.
    PairingReply,
    /// The reply to writing the user list.
    WriteListReply,
    /// The reply to reading the profile selected on the panel.
    ProfileReply,
    /// Closing the scan session.
    CloseSession,
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Step::Connect => "connecting",
            Step::Greeting => "scanner greeting",
            Step::SendControl => "sending the control command",
            Step::SendScsi => "sending the SCSI command",
            Step::ScsiReply => "reply to a SCSI command",
            Step::UserListReply => "reply to the user list",
            Step::PairingReply => "reply to the start of pairing",
            Step::WriteListReply => "reply to writing the user list",
            Step::ProfileReply => "reply to the selected profile",
            Step::CloseSession => "closing the scan session",
        })
    }
}
