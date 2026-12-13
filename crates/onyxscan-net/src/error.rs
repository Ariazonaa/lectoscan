use std::io;

use onyxscan_proto::scsi::Sense;

/// Everything that can go wrong talking to the scanner.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// An operation did not finish in time; names what.
    #[error("Zeitüberschreitung: {0}")]
    Timeout(&'static str),
    /// Connecting or talking to the scanner failed at socket level.
    #[error("Scanner nicht erreichbar: {0}")]
    Unreachable(io::Error),
    /// The scanner did not accept our registration.
    #[error(
        "Scanner ist belegt oder antwortet nicht auf die Anmeldung: ScanSnap Home beenden und erneut versuchen"
    )]
    Busy,
    /// Our host is not the one selected on the touch panel (registration error fffffff9).
    #[error("Onyxscan ist am Scanner nicht ausgewählt: am Display den Benutzer „Onyxscan“ wählen")]
    NotSelected,
    /// The scanner refused a request.
    #[error("Scanner lehnt ab: {0}")]
    Rejected(String),
    /// No paper in the feeder.
    #[error("Kein Papier im Einzug")]
    FeederEmpty,
    /// A scan stopped after at least one complete sheet; `pages` holds the sheets that are done.
    #[error("Scan nach {} Seiten abgebrochen: {cause}", .pages.len())]
    Partial {
        /// Pages of the complete sheets.
        pages: Vec<crate::Page>,
        /// Why the scan stopped.
        cause: Box<Error>,
    },
    /// The scanner reported a SCSI error.
    #[error(
        "{} (Sense {}/{:02x}/{:02x})",
        .0.description().unwrap_or("Scanner meldet Fehler"),
        .0.key,
        .0.asc,
        .0.ascq
    )]
    Scanner(Sense),
    /// Unexpected bytes or an unusable channel.
    #[error("Protokollfehler: {0}")]
    Protocol(String),
    /// The scanner refused the user list (code from bytes 8..12 of its reply).
    #[error(
        "Scanner lehnt die Benutzerliste ab (Code {0:08x}); mögliche Ursachen: zu viele Benutzer am Scanner, Name zu lang"
    )]
    ListRejected(u32),
    /// The user list from the scanner cannot be extended safely.
    #[error("Benutzerliste unbrauchbar: {0}")]
    List(String),
    /// The backup of the user list could not be stored; nothing was changed.
    #[error("Sicherung der Benutzerliste fehlgeschlagen, nichts geändert: {0}")]
    Backup(String),
    /// The identity file is missing or malformed.
    #[error("Kennung unbrauchbar: {0}")]
    Identity(String),
}
