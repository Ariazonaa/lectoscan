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
    /// The person stopped the scan (see [`Stop`](crate::Stop)).
    #[error("the scan was cancelled")]
    Cancelled,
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
    /// The scanner's status reported a double feed after a sheet it read to the end (the
    /// iX1600: an overlapping sheet, such as one with a sticky note, or sheets stuck together);
    /// `code` is the status error code (`0x55` seen). The sheet's pages are kept.
    #[error(
        "double feed: the scanner reports an overlapping sheet or two sheets at once (status error code {code:02x})"
    )]
    Overlap {
        /// Error code from the status (byte 7).
        code: u8,
    },
    /// Unexpected bytes or an unusable channel.
    #[error("protocol error: {0}")]
    Protocol(String),
    /// The scanner refused the user list (code from bytes 8..12 of its reply).
    #[error(
        "scanner refuses the user list (code {0:08x}); possible causes: too many users on the scanner, name too long"
    )]
    ListRejected(u32),
    /// The scanner could not open the shared folder of a profile it saves with by itself; it
    /// tries that while it takes the list, and nothing was written.
    #[error(
        "the scanner cannot open the network folder (code {0:08x}): check address, folder, user and password; the server has to offer SMB 3"
    )]
    FolderRefused(u32),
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
    /// The scanner (an iX2500) has no approved key for Lectoscan stored on this computer, or it
    /// no longer accepts the stored one: pair again.
    #[error("Lectoscan is not paired with this scanner yet: pair it (confirm on the touch panel)")]
    NotPaired,
    /// The scanner presented another TLS key than the one stored when it was paired. Never
    /// accepted silently: the user has to forget the old key on purpose.
    #[error(
        "the scanner's certificate changed since it was paired (stored key {pinned}, now {presented}); nothing was sent. If the scanner was reset or replaced, forget its certificate and pair again"
    )]
    CertificateChanged {
        /// SHA-256 of the stored SubjectPublicKeyInfo, hex.
        pinned: String,
        /// SHA-256 of the presented one, hex.
        presented: String,
    },
    /// Pairing was denied on the touch panel.
    #[error("pairing was denied on the scanner's touch panel")]
    ApprovalDenied,
    /// The approval prompt on the touch panel expired, or nobody confirmed it in time.
    #[error("nobody confirmed the pairing on the scanner's touch panel in time")]
    ApprovalExpired,
    /// The scanner (an iX500, iX100 or iX110) refused its Wi-Fi password: the factory one (the
    /// last four digits of the serial number) when `entered` is false, the one the user entered
    /// otherwise.
    #[error(
        "the scanner refuses the Wi-Fi password{}: enter the scanner's password (unless it was changed, the last four digits of the serial number on the scanner's label)",
        if *.entered { " entered" } else { "" }
    )]
    Password {
        /// Whether the refused password was entered by the user (else the factory one).
        entered: bool,
    },
    /// The scanner (an iX500, iX100 or iX110) knows no host ID Lectoscan could use: it lets in
    /// only computers that ScanSnap Home set up for Wi-Fi over USB once.
    #[error(
        "the scanner does not know this computer: set it up once for Wi-Fi with ScanSnap Home over USB, quit ScanSnap Home, then pair again"
    )]
    HostNotRegistered,
    /// The scanner model cannot do this with Lectoscan yet; names what.
    #[error("not supported on the {model} yet: {what}")]
    NotSupported {
        /// The model, e.g. `ScanSnap iX2500`.
        model: &'static str,
        /// What, in plain English.
        what: &'static str,
    },
    /// The scanner (an iX1300) has no computer registered, or refused the registered host ID
    /// (reservation result -6 or -7): it has to be set up once with ScanSnap Home.
    #[error(
        "the scanner has no computer registered yet: set it up once with ScanSnap Home (Wi-Fi setup), quit ScanSnap Home, then try again"
    )]
    NoHostId,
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
    /// The reply to an HTTPS request (iX2500).
    ApiReply,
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
            Step::ApiReply => "the scanner's reply over HTTPS",
        })
    }
}
