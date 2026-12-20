//! Waiting for the scan button on the scanner's panel.

use std::time::Duration;

use crate::{Error, Session};

/// Default interval between status polls.
pub const DEFAULT_POLL: Duration = Duration::from_millis(250);

/// Polls the status (C2) every `poll` and returns as soon as the button was pressed.
///
/// Every signal counts: the request in byte 14 and the one-poll pulse in byte 4 (see
/// `Status::button_requested`), and the UDP notice of models that send one (see
/// [`Session::take_button_press`]). Errors from the status call are returned unchanged.
pub async fn wait_for_button(session: &mut Session, poll: Duration) -> Result<(), Error> {
    loop {
        if session.status().await?.button_requested() || session.take_button_press() {
            return Ok(());
        }
        tokio::time::sleep(poll).await;
    }
}
