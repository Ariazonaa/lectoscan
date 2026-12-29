//! A program or script of the user's own after each saved document (`--after-save`): the
//! document's files are its arguments, what else is known is in its environment.
//!
//! Only the machine's owner chooses it, with an option or in the environment, never the web
//! interface: whoever has its password must not be able to run programs here.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use lectoscan_app::after_save;
use lectoscan_automation::hub::Document;
use lectoscan_automation::{Event, Hub};
use tokio::sync::{broadcast, mpsc};

/// Longest time it may take for one document; then it is ended.
pub const LIMIT: Duration = Duration::from_secs(600);

/// Runs for one document after the other, in the order they were saved.
pub struct Running {
    /// Its end lets the queue run dry.
    listening: tokio::task::JoinHandle<()>,
    working: tokio::task::JoinHandle<()>,
}

impl Running {
    /// Waits until it ran for everything saved so far.
    pub async fn stop(self) {
        // what is told already is taken before the listener ends
        tokio::time::sleep(Duration::from_millis(50)).await;
        self.listening.abort();
        let _ = self.listening.await;
        let _ = self.working.await;
    }
}

/// Whether `program` can be used; an error in English for the start.
pub fn check(program: &Path) -> Result<(), String> {
    after_save::check_program(program).map_err(|e| format!("--after-save: {e}"))
}

/// Starts `program` for every document saved from now on.
pub fn start(hub: &Arc<Hub>, program: PathBuf, limit: Duration) -> Running {
    let mut events = hub.subscribe();
    let core = hub.core().clone();
    // no document is missed while the program still works on another one
    let (tx, mut rx) = mpsc::unbounded_channel();
    let log = core.log().clone();
    let listening = tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(Event::Saved(doc)) => {
                    let _ = tx.send(doc);
                }
                Ok(_) => {}
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    log.warn(format!("after saving: {n} events missed"));
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    let working = tokio::spawn(async move {
        while let Some(doc) = rx.recv().await {
            match run(&program, &doc, limit).await {
                Ok(()) => core.log().info("after saving: the program is done"),
                Err(e) => core.log().error(format!("after saving: the program {e}")),
            }
        }
    });
    Running { listening, working }
}

/// Whether an environment variable is one of this service's.
fn is_own(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    name.starts_with("LECTOSCAN_") || name.starts_with("ONYXSCAN_")
}

async fn run(program: &Path, doc: &Document, limit: Duration) -> Result<(), String> {
    let (start, first) = after_save::starts(program);
    let mut cmd = tokio::process::Command::from(after_save::command(start));
    cmd.args(first).args(&doc.files);
    // this service's own settings hold passwords and tokens
    for (name, _) in std::env::vars_os() {
        if is_own(&name.to_string_lossy()) {
            cmd.env_remove(name);
        }
    }
    let pages = doc.pages.to_string();
    for (name, value) in [
        ("LECTOSCAN_NAME", Some(&doc.name)),
        ("LECTOSCAN_PROFILE", Some(&doc.profile)),
        ("LECTOSCAN_PAGES", Some(&pages)),
        ("LECTOSCAN_TIME", Some(&doc.time)),
        ("LECTOSCAN_PAPERLESS_TASK", doc.paperless_task.as_ref()),
        ("LECTOSCAN_WEBDAV", doc.webdav.as_ref()),
        ("LECTOSCAN_S3", doc.s3.as_ref()),
    ] {
        if let Some(v) = value {
            cmd.env(name, v);
        }
    }
    cmd.stdin(std::process::Stdio::null()).kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| format!("did not start: {e}"))?;
    match tokio::time::timeout(limit, child.wait()).await {
        Ok(Ok(status)) if status.success() => Ok(()),
        Ok(Ok(status)) => Err(format!("failed ({status})")),
        Ok(Err(e)) => Err(format!("is lost: {e}")),
        Err(_) => {
            let _ = child.kill().await;
            Err(format!("took over {} s and was ended", limit.as_secs()))
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_program_gets_none_of_the_services_secrets() {
        for name in [
            "LECTOSCAN_PAPERLESS_TOKEN",
            "lectoscan_s3_secret",
            "ONYXSCAN_API_TOKEN",
        ] {
            assert!(super::is_own(name), "{name}");
        }
        assert!(!super::is_own("PATH") && !super::is_own("MY_LECTOSCAN_X"));
    }
}
