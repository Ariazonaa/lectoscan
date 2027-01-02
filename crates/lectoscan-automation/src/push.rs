//! Tells the phone (see [`lectoscan_app::push`]) when a scan failed or could not be delivered and,
//! if wanted, of every saved document.

use std::sync::Arc;
use std::time::{Duration, Instant};

use lectoscan_app::i18n::{t, tf};
use lectoscan_app::push::{self, Push};
use tokio::sync::broadcast;

use crate::hub::{Event, Hub};

/// The same message again within this time is not sent: a server that is away would fill the phone.
const REPEAT: Duration = Duration::from_secs(10 * 60);

/// Follows the hub's events as long as it lives. Reads the settings for each, so a change counts at
/// once.
pub async fn follow(hub: Arc<Hub>) {
    let mut events = hub.subscribe();
    let core = hub.core().clone();
    drop(hub);
    let mut last: Option<(String, Instant)> = None;
    loop {
        let event = match events.recv().await {
            Ok(e) => e,
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => return,
        };
        let settings = core.settings().push;
        let Some(text) = text(&event, &settings) else {
            continue;
        };
        if last
            .as_ref()
            .is_some_and(|(l, at)| *l == text && at.elapsed() < REPEAT)
        {
            continue;
        }
        match push::send(&core, &settings, &text).await {
            Ok(()) => last = Some((text, Instant::now())),
            Err(e) => core.log().warn(format!("notification not sent: {e}")),
        }
    }
}

/// What `event` is worth telling.
fn text(event: &Event, settings: &Push) -> Option<String> {
    if settings.service == push::Service::Off {
        return None;
    }
    match event {
        // somebody stands in front of the scanner and sees that no paper was in
        Event::ScanFailed { message, .. } if *message == t("net.feeder_empty") => None,
        Event::ScanFailed {
            profile, message, ..
        } => Some(format!("{profile}: {message}")),
        Event::Saved(d) if settings.saved => Some(tf("push.saved", &[("name", &d.name)])),
        _ => None,
    }
}
