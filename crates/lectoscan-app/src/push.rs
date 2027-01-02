//! Notifications on the phone: through ntfy, Pushover, Gotify, Telegram or Discord, for a service
//! nobody sits in front of. Off until it is set up; then the chosen service gets a short text, never
//! a page or its text.
//!
//! The secret of each service (a token, for Discord the webhook's address) is kept with the other
//! secrets and appears in no message and no log: [`Error`] names no address.

use std::time::Duration;

use reqwest::{RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::core::Core;
use crate::diag::Secret;
use crate::i18n::{t, tf};
use crate::paperless;
use crate::secrets::{AUTOMATION, Kind};

/// Longest wait for the service.
const TIMEOUT: Duration = Duration::from_secs(20);
/// ntfy's own server, used when none is given.
pub const NTFY: &str = "https://ntfy.sh";
/// The title of every message.
const TITLE: &str = "Lectoscan";
/// A text longer than this is cut: every service takes at least so much.
const MAX_TEXT: usize = 1000;

/// Who delivers the messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Service {
    Ntfy,
    Pushover,
    Gotify,
    Telegram,
    Discord,
    /// Nobody. A value of a newer version reads as this.
    #[default]
    #[serde(other)]
    Off,
}

/// The settings; the secret is kept apart (see [`crate::secrets::Kind::PushToken`]).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Push {
    pub service: Service,
    /// The server's address (Gotify; ntfy: empty for its own).
    pub server: String,
    /// Whom it goes to: the topic (ntfy), the user key (Pushover), the chat (Telegram).
    pub to: String,
    /// Also when a document was saved, not only when something went wrong.
    pub saved: bool,
}

/// Why a message did not go out.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("not all fields are filled in")]
    Missing,
    #[error("the address cannot be read")]
    Address,
    #[error("the service refused it ({0})")]
    Refused(u16),
    #[error("{0}")]
    Connection(paperless::Error),
}

/// The message for `e` in the active language.
pub fn error_message(e: &Error) -> String {
    match e {
        Error::Missing => t("push.error.missing"),
        Error::Address => t("push.error.address"),
        Error::Refused(code) => tf("push.error.refused", &[("code", &code.to_string())]),
        Error::Connection(e) => tf("push.error.connection", &[("error", &e.to_string())]),
    }
}

impl Push {
    /// The settings as they are kept: without spaces around, and nothing a service does not use.
    pub fn tidy(mut self) -> Push {
        self.server = match self.service {
            Service::Ntfy | Service::Gotify => self.server.trim().to_owned(),
            _ => String::new(),
        };
        self.to = match self.service {
            Service::Ntfy | Service::Pushover | Service::Telegram => self.to.trim().to_owned(),
            _ => String::new(),
        };
        self
    }

    /// Whether `token` and the fields are enough to send anything.
    pub fn complete(&self, token: &str) -> Result<(), Error> {
        let client = client()?;
        self.request(&client, token, "", "").map(|_| ())
    }

    /// Sends `text` under `title`.
    pub async fn send(&self, token: &str, title: &str, text: &str) -> Result<(), Error> {
        let client = client()?;
        let request = self.request(&client, token, title, text)?;
        let answer = request
            .send()
            .await
            .map_err(|e| Error::Connection(paperless::request_error(e)))?;
        match answer.status() {
            s if s.is_success() => Ok(()),
            s => Err(Error::Refused(s.as_u16())),
        }
    }

    fn request(
        &self,
        client: &reqwest::Client,
        token: &str,
        title: &str,
        text: &str,
    ) -> Result<RequestBuilder, Error> {
        let token = token.trim();
        let to = self.to.trim();
        let text: String = text.chars().take(MAX_TEXT).collect();
        let needed = |s: &str| (!s.is_empty()).then_some(()).ok_or(Error::Missing);
        let fixed = |s: &str| Url::parse(s).map_err(|_| Error::Address);
        let json = |url: Url, v: serde_json::Value| {
            client
                .post(url)
                .header("Content-Type", "application/json")
                .body(v.to_string())
        };
        Ok(match self.service {
            Service::Off => return Err(Error::Missing),
            Service::Ntfy => {
                needed(to)?;
                let server = if self.server.trim().is_empty() {
                    NTFY
                } else {
                    &self.server
                };
                // as JSON to the server itself: a header could not hold an umlaut
                let r = json(
                    server_url(server)?,
                    json!({"topic": to, "title": title, "message": text}),
                );
                match token {
                    "" => r,
                    token => r.bearer_auth(token),
                }
            }
            Service::Pushover => {
                needed(token)?;
                needed(to)?;
                json(
                    fixed("https://api.pushover.net/1/messages.json")?,
                    json!({"token": token, "user": to, "title": title, "message": text}),
                )
            }
            Service::Gotify => {
                needed(token)?;
                let url = server_url(&self.server)?
                    .join("message")
                    .map_err(|_| Error::Address)?;
                json(url, json!({"title": title, "message": text, "priority": 5}))
                    .header("X-Gotify-Key", token)
            }
            Service::Telegram => {
                needed(token)?;
                needed(to)?;
                // the token is a part of the path: nothing in it may lead elsewhere
                let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-');
                if !token.chars().all(plain) {
                    return Err(Error::Address);
                }
                json(
                    fixed(&format!("https://api.telegram.org/bot{token}/sendMessage"))?,
                    json!({"chat_id": to, "text": format!("{title}\n{text}")}),
                )
            }
            Service::Discord => {
                needed(token)?;
                let url = fixed(token)?;
                let host = url.host_str().unwrap_or_default();
                let discord = ["discord.com", "discordapp.com"]
                    .iter()
                    .any(|d| host == *d || host.ends_with(&format!(".{d}")));
                if url.scheme() != "https" || !discord || !url.path().starts_with("/api/webhooks/")
                {
                    return Err(Error::Address);
                }
                json(
                    url,
                    json!({
                        "content": format!("**{title}**\n{text}"),
                        // a name in the text calls nobody
                        "allowed_mentions": {"parse": []},
                    }),
                )
            }
        })
    }
}

/// The secret for `push`: `typed`, or the stored one when nothing was typed and it goes to the same
/// service and server as before. To another one it is never sent.
fn secret(core: &Core, push: &Push, typed: Option<&str>) -> Result<String, String> {
    if let Some(t) = typed.map(str::trim).filter(|t| !t.is_empty()) {
        return Ok(t.to_owned());
    }
    let now = core.settings().push;
    if (now.service, &now.server) != (push.service, &push.server) {
        return Ok(String::new());
    }
    stored(core)
}

fn stored(core: &Core) -> Result<String, String> {
    core.secret_store()
        .get(Kind::PushToken, AUTOMATION)
        .map(Option::unwrap_or_default)
        .map_err(|e| tf("error.password_store", &[("error", &e)]))
}

/// Whether a secret is stored.
pub fn has_token(core: &Core) -> bool {
    stored(core).is_ok_and(|t| !t.is_empty())
}

/// Stores the settings with the secret `typed` (`None` or empty: as it was). Returns the secret in
/// use, for a store of the caller's own; `None` when there is none.
pub fn save(core: &Core, push: Push, typed: Option<&str>) -> Result<Option<String>, String> {
    let push = push.tidy();
    let token = match push.service {
        Service::Off => String::new(),
        _ => {
            let token = secret(core, &push, typed)?;
            push.complete(&token).map_err(|e| error_message(&e))?;
            token
        }
    };
    let store = core.secret_store();
    if token.is_empty() {
        store.delete(Kind::PushToken, AUTOMATION)
    } else {
        protect(core, &token);
        store.set(Kind::PushToken, AUTOMATION, &token)
    }
    .map_err(|e| tf("error.password_store", &[("error", &e)]))?;
    let mut s = core.settings();
    s.push = push;
    core.set_settings(s)?;
    Ok((!token.is_empty()).then_some(token))
}

/// Keeps `token` out of the log.
fn protect(core: &Core, token: &str) {
    core.log().protect(Secret::Id, token);
}

/// Sends a test message with what is typed in the settings, before anything is stored.
pub async fn test(core: &Core, push: Push, typed: Option<&str>) -> Result<(), String> {
    let push = push.tidy();
    let token = secret(core, &push, typed)?;
    protect(core, &token);
    push.send(&token, TITLE, &t("push.test_text"))
        .await
        .map_err(|e| error_message(&e))
}

/// Sends `text` with the stored settings `push`.
pub async fn send(core: &Core, push: &Push, text: &str) -> Result<(), Error> {
    let token = stored(core).map_err(|_| Error::Missing)?;
    push.send(&token, TITLE, text).await
}

fn client() -> Result<reqwest::Client, Error> {
    paperless::client(TIMEOUT).map_err(Error::Connection)
}

fn server_url(input: &str) -> Result<Url, Error> {
    paperless::server_url(input).map_err(|e| match e {
        paperless::Error::NoUrl => Error::Missing,
        _ => Error::Address,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push(service: Service, server: &str, to: &str) -> Push {
        Push {
            service,
            server: server.into(),
            to: to.into(),
            saved: false,
        }
    }

    /// Address, headers and body of the request.
    fn built(
        p: &Push,
        token: &str,
    ) -> Result<(String, reqwest::Request, serde_json::Value), Error> {
        let client = client().unwrap();
        let r = p
            .request(&client, token, "Lectoscan", "Papierstau: Blatt 3")?
            .build()
            .unwrap();
        let body = serde_json::from_slice(r.body().unwrap().as_bytes().unwrap()).unwrap();
        Ok((r.url().to_string(), r, body))
    }

    #[test]
    fn each_service_gets_what_its_documentation_asks_for() {
        let (url, r, b) = built(&push(Service::Ntfy, "", "my-scans"), "").unwrap();
        assert_eq!(url, "https://ntfy.sh/");
        assert!(r.headers().get("authorization").is_none());
        assert_eq!(
            b,
            json!({"topic": "my-scans", "title": "Lectoscan", "message": "Papierstau: Blatt 3"})
        );
        let own = push(Service::Ntfy, "http://192.0.2.5:8080", "scans");
        let (url, r, _) = built(&own, "tk_made_up").unwrap();
        assert_eq!(url, "http://192.0.2.5:8080/");
        assert_eq!(r.headers()["authorization"], "Bearer tk_made_up");

        let (url, _, b) = built(&push(Service::Pushover, "", "user"), "app").unwrap();
        assert_eq!(url, "https://api.pushover.net/1/messages.json");
        assert_eq!((&b["token"], &b["user"]), (&json!("app"), &json!("user")));

        let gotify = push(Service::Gotify, "https://push.example.org/gotify", "");
        let (url, r, b) = built(&gotify, "key").unwrap();
        assert_eq!(url, "https://push.example.org/gotify/message");
        assert_eq!(r.headers()["x-gotify-key"], "key");
        assert_eq!(b["priority"], 5);

        let (url, _, b) = built(&push(Service::Telegram, "", "-100123"), "12:ab_C-d").unwrap();
        assert_eq!(url, "https://api.telegram.org/bot12:ab_C-d/sendMessage");
        assert_eq!(b["chat_id"], "-100123");
        assert_eq!(b["text"], "Lectoscan\nPapierstau: Blatt 3");

        let hook = "https://discord.com/api/webhooks/1/made-up";
        let (url, _, b) = built(&push(Service::Discord, "", ""), hook).unwrap();
        assert_eq!(url, hook);
        assert_eq!(b["allowed_mentions"], json!({"parse": []}));
    }

    #[test]
    fn what_is_missing_or_wrong_is_said_before_anything_is_sent() {
        let err = |p: Push, token: &str| p.complete(token).unwrap_err();
        assert_eq!(err(push(Service::Off, "", ""), "x"), Error::Missing);
        assert_eq!(err(push(Service::Ntfy, "", " "), ""), Error::Missing);
        assert_eq!(err(push(Service::Pushover, "", "user"), ""), Error::Missing);
        assert_eq!(err(push(Service::Gotify, "", ""), "key"), Error::Missing);
        assert_eq!(
            err(push(Service::Gotify, "ftp://nas", ""), "key"),
            Error::Address
        );
        assert_eq!(
            err(push(Service::Telegram, "", "1"), "x/../y?z"),
            Error::Address
        );
        for hook in [
            "http://discord.com/api/webhooks/1/x",
            "https://discord.com.example.org/api/webhooks/1/x",
            "https://discord.com/login",
            "no address",
        ] {
            assert_eq!(
                err(push(Service::Discord, "", ""), hook),
                Error::Address,
                "{hook}"
            );
        }
    }

    #[test]
    fn a_service_of_a_newer_version_reads_as_off() {
        let p: Push = serde_json::from_str(r#"{"service": "pigeon", "to": "x"}"#).unwrap();
        assert_eq!(p.service, Service::Off);
        assert_eq!(p.tidy().to, "");
    }
}
