//! `lectoscan-service scan` and `status`: they ask the running service through its local API
//! (see `lectoscan_automation::api`), so a cron job or a shell script can scan.
//!
//! Plain English, like the rest of the command line; the reasons the service gives (an empty
//! feeder, a paper jam) come in the language of its settings.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// How long `status` waits for an answer.
pub const STATUS_WAIT: Duration = Duration::from_secs(10);
/// How long `scan` waits: a thick stack with text recognition takes minutes.
pub const SCAN_WAIT: Duration = Duration::from_secs(30 * 60);

/// An answer of the API.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub body: Value,
}

/// Where to reach the API: its address, or this machine when it listens on every address.
pub fn api_addr(bind: IpAddr, port: u16) -> SocketAddr {
    let ip = match bind {
        IpAddr::V4(a) if a.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(a) if a.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        other => other,
    };
    SocketAddr::new(ip, port)
}

/// One request to the API at `addr` with `token`; `body` is JSON.
pub async fn request(
    addr: SocketAddr,
    token: &str,
    method: &str,
    path: &str,
    body: Option<&str>,
    wait: Duration,
) -> Result<Reply, String> {
    let talk = async {
        let mut s = TcpStream::connect(addr).await.map_err(|e| {
            format!(
                "the service's API does not answer at {addr} ({e}); is the service running with \
                 LECTOSCAN_API=on and the same port?"
            )
        })?;
        let body = body.unwrap_or("");
        let req = format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\n\
             Accept: application/json\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        s.write_all(req.as_bytes())
            .await
            .map_err(|e| format!("API: {e}"))?;
        let mut raw = Vec::new();
        s.read_to_end(&mut raw)
            .await
            .map_err(|e| format!("API: {e}"))?;
        parse(&raw)
    };
    tokio::time::timeout(wait, talk)
        .await
        .map_err(|_| "the service's API did not answer in time".to_owned())?
}

/// The status and JSON body of a raw HTTP/1.1 answer.
fn parse(raw: &[u8]) -> Result<Reply, String> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "the API's answer is incomplete".to_owned())?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "the API's answer is not HTTP".to_owned())?;
    let body = serde_json::from_slice(&raw[split + 4..]).unwrap_or(Value::Null);
    Ok(Reply { status, body })
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// The status for people.
pub fn describe_status(v: &Value) -> String {
    let mut out = Vec::new();
    let state = if v["scanning"] == true {
        "scanning".to_owned()
    } else if v["connected"] == true {
        "ready".to_owned()
    } else {
        text(&v["connection"]).replace('_', " ")
    };
    out.push(format!("Scanner: {state}"));
    out.push(format!(
        "Paper in the feeder: {}",
        match v["paper"].as_bool() {
            Some(true) => "yes",
            Some(false) => "no",
            None => "not known yet",
        }
    ));
    out.push(format!("Active profile: {}", text(&v["profile"])));
    if let Some(n) = v["pages_total"].as_u64() {
        out.push(format!("Pages scanned in total: {n}"));
    }
    let last = &v["last_scan"];
    if last.is_object() {
        out.push(format!(
            "Last saved: {} ({} pages, {}, profile {})",
            text(&last["name"]),
            last["pages"],
            text(&last["time"]),
            text(&last["profile"])
        ));
    } else {
        out.push("Last saved: nothing yet".to_owned());
    }
    out.join("\n")
}

/// What a scan did, for people.
pub fn describe_scan(v: &Value) -> String {
    let mut out = Vec::new();
    if v["profile"].is_string() {
        out.push(format!(
            "Scanned with \"{}\": {} pages",
            text(&v["profile"]),
            v["pages"]
        ));
    }
    for d in v["documents"].as_array().into_iter().flatten() {
        if let Some(f) = d["file"].as_str() {
            out.push(format!("Saved: {f}"));
        }
        if let Some(task) = d["paperless_task"].as_str() {
            out.push(format!("Sent to Paperless-ngx (task {task})"));
        }
        if let Some(file) = d["webdav"].as_str() {
            out.push(format!("Uploaded to WebDAV: {file}"));
        }
        if let Some(file) = d["s3"].as_str() {
            out.push(format!("Uploaded to S3: {file}"));
        }
        if let Some(note) = d["note"].as_str() {
            out.push(format!("  {note}"));
        }
    }
    if let Some(e) = v["error"].as_str() {
        out.push(format!("Problem: {e}"));
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn answers_are_read_and_told_plainly() {
        let r = parse(b"HTTP/1.1 409 Conflict\r\ncontent-length: 17\r\n\r\n{\"error\":\"busy\"}")
            .unwrap();
        assert_eq!(r.status, 409);
        assert_eq!(r.body["error"], "busy");
        assert!(parse(b"garbage").is_err());
        let s = describe_status(&json!({
            "connected": true, "scanning": false, "paper": null, "connection": "connected",
            "profile": "Document",
            "last_scan": {"name": "a.pdf", "pages": 2, "time": "2026-12-18T09:30:00Z",
                          "profile": "Gray"}
        }));
        assert!(s.contains("Scanner: ready"), "{s}");
        assert!(s.contains("not known yet"), "{s}");
        assert!(s.contains("Last saved: a.pdf (2 pages"), "{s}");
        assert!(!s.contains("Pages scanned"), "not read yet: no line");
        let s = describe_status(&json!({"connected": true, "pages_total": 2008}));
        assert!(s.contains("Pages scanned in total: 2008"), "{s}");
        let s = describe_scan(&json!({
            "profile": "Gray", "pages": 4, "error": null,
            "documents": [{"file": "/srv/scans/a.pdf", "paperless_task": null, "note": null}]
        }));
        assert_eq!(s, "Scanned with \"Gray\": 4 pages\nSaved: /srv/scans/a.pdf");
        assert_eq!(
            api_addr("0.0.0.0".parse().unwrap(), 8765),
            "127.0.0.1:8765".parse().unwrap()
        );
        assert_eq!(
            api_addr("192.0.2.4".parse().unwrap(), 1),
            "192.0.2.4:1".parse().unwrap()
        );
    }
}
