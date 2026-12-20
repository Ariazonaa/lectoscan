//! One HTTP/1.1 request per TLS connection, as the iX2500 expects it (snapctl
//! `docs/protocol.md` sections 3 and 4.1): `Host` and `Connection: close`, a JSON or multipart
//! body for writes, query values sent as they are. The reply is read up to its
//! `Content-Length` (the scanner sends no chunked encoding).

use std::net::SocketAddrV4;
use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::{IpAddr, ServerName};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

use super::tls::{PinPolicy, PinnedVerifier, client_config};
use crate::{Error, Step};

/// Time to connect, finish the handshake and for each wait for data.
const IDLE: Duration = Duration::from_secs(20);
/// Largest reply accepted: a page JPEG (see [`crate::MAX_PAGE_BYTES`]) plus headers.
const MAX_REPLY: usize = crate::MAX_PAGE_BYTES + 64 * 1024;
/// Largest header block.
const MAX_HEAD: usize = 64 * 1024;

/// A request.
#[derive(Debug, Clone)]
pub(crate) struct Request<'a> {
    /// `GET` or `POST`.
    pub method: &'static str,
    /// The path, e.g. `/api/v2/session/`.
    pub path: &'a str,
    /// The query without `?`, empty for none.
    pub query: &'a str,
    /// `Authorization: Bearer <token>`.
    pub token: Option<&'a str>,
    /// Content type and body of a write.
    pub body: Option<(&'a str, &'a [u8])>,
}

/// A reply: the status and the body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

/// What one exchange learned about the scanner's key.
#[derive(Debug, Clone, Default)]
pub(crate) struct Seen {
    /// The certificate presented in the handshake, DER.
    pub cert: Option<Vec<u8>>,
}

fn head(req: &Request<'_>, host: &str) -> Vec<u8> {
    let target = if req.query.is_empty() {
        req.path.to_owned()
    } else {
        format!("{}?{}", req.path, req.query)
    };
    let mut h = format!(
        "{} {target} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n",
        req.method
    );
    if let Some(t) = req.token {
        h.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    match req.body {
        Some((ctype, body)) => h.push_str(&format!(
            "Content-Type: {ctype}\r\nContent-Length: {}\r\n",
            body.len()
        )),
        None if req.method == "POST" => h.push_str("Content-Length: 0\r\n"),
        None => {}
    }
    h.push_str("\r\n");
    let mut out = h.into_bytes();
    if let Some((_, body)) = req.body {
        out.extend_from_slice(body);
    }
    out
}

/// Status and `Content-Length` of a header block (without the empty line).
fn parse_head(text: &str) -> Option<(u16, Option<usize>)> {
    let mut lines = text.split("\r\n");
    let status_line = lines.next()?;
    let mut parts = status_line.splitn(3, ' ');
    let version = parts.next()?;
    if !version.starts_with("HTTP/1.") {
        return None;
    }
    let status = parts.next()?.parse().ok()?;
    let mut length = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            length = Some(v.trim().parse().ok()?);
        }
    }
    Some((status, length))
}

fn timeout_err() -> Error {
    Error::Timeout(Step::ApiReply)
}

fn pinned_err(seen: &PinnedVerifier) -> Option<Error> {
    seen.mismatch()
        .map(|(pin, presented)| Error::CertificateChanged {
            pinned: lectoscan_proto::ix2500::lower_hex(&pin),
            presented: lectoscan_proto::ix2500::lower_hex(&presented),
        })
}

/// Sends `req` to `addr` over a new TLS connection that accepts what `policy` allows. A key
/// other than the pinned one is [`Error::CertificateChanged`] (nothing was sent).
pub(crate) async fn send(
    addr: SocketAddrV4,
    policy: PinPolicy,
    req: &Request<'_>,
) -> Result<(Reply, Seen), Error> {
    let verifier = Arc::new(PinnedVerifier::new(policy));
    let connector = TlsConnector::from(client_config(verifier.clone()));
    let tcp = match tokio::time::timeout(IDLE, TcpStream::connect(addr)).await {
        Err(_) => return Err(Error::Timeout(Step::Connect)),
        Ok(Err(e)) => return Err(Error::Unreachable(e)),
        Ok(Ok(s)) => s,
    };
    let _ = tcp.set_nodelay(true);
    let name = ServerName::IpAddress(IpAddr::from(std::net::IpAddr::V4(*addr.ip())));
    let mut tls = match tokio::time::timeout(IDLE, connector.connect(name, tcp)).await {
        Err(_) => return Err(Error::Timeout(Step::Connect)),
        Ok(Err(e)) => {
            return Err(pinned_err(&verifier).unwrap_or_else(|| {
                Error::Protocol(format!("TLS handshake with the scanner failed: {e}"))
            }));
        }
        Ok(Ok(s)) => s,
    };
    let seen = Seen {
        cert: verifier.presented(),
    };
    let host = if addr.port() == lectoscan_proto::ix2500::PORT {
        addr.ip().to_string()
    } else {
        addr.to_string()
    };
    let bytes = head(req, &host);
    match tokio::time::timeout(IDLE, tls.write_all(&bytes)).await {
        Err(_) => return Err(timeout_err()),
        Ok(Err(e)) => return Err(Error::Unreachable(e)),
        Ok(Ok(())) => {}
    }
    let _ = tokio::time::timeout(IDLE, tls.flush()).await;
    let mut buf = Vec::with_capacity(16 * 1024);
    let mut chunk = vec![0u8; 64 * 1024];
    let mut parsed: Option<(u16, Option<usize>, usize)> = None;
    loop {
        if let Some((_, Some(len), at)) = parsed
            && buf.len() >= at + len
        {
            break;
        }
        let n = match tokio::time::timeout(IDLE, tls.read(&mut chunk)).await {
            Err(_) => return Err(timeout_err()),
            // a close without close_notify ends the reply as well (Connection: close)
            Ok(Err(e)) if parsed.is_some() && e.kind() == std::io::ErrorKind::UnexpectedEof => 0,
            Ok(Err(e)) => return Err(Error::Unreachable(e)),
            Ok(Ok(n)) => n,
        };
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > MAX_REPLY {
            return Err(Error::Protocol(format!(
                "reply to {} larger than {MAX_REPLY} bytes",
                req.path
            )));
        }
        if parsed.is_none()
            && let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n")
        {
            let text = String::from_utf8_lossy(&buf[..end]).into_owned();
            let (status, len) = parse_head(&text)
                .ok_or_else(|| Error::Protocol(format!("no HTTP reply to {}", req.path)))?;
            if len.is_some_and(|l| l > MAX_REPLY) {
                return Err(Error::Protocol(format!(
                    "reply to {} larger than {MAX_REPLY} bytes",
                    req.path
                )));
            }
            parsed = Some((status, len, end + 4));
        } else if parsed.is_none() && buf.len() > MAX_HEAD {
            return Err(Error::Protocol(format!("no HTTP reply to {}", req.path)));
        }
    }
    let _ = tokio::time::timeout(Duration::from_millis(200), tls.shutdown()).await;
    let Some((status, len, at)) = parsed else {
        return Err(Error::Protocol(format!(
            "the scanner closed the connection without a reply to {}",
            req.path
        )));
    };
    let mut body = buf.split_off(at);
    if let Some(len) = len {
        if body.len() < len {
            return Err(Error::Protocol(format!(
                "reply to {} cut short ({} of {len} bytes)",
                req.path,
                body.len()
            )));
        }
        body.truncate(len);
    }
    Ok((Reply { status, body }, seen))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_head_as_the_scanner_expects_it() {
        let get = Request {
            method: "GET",
            path: "/api/v2/device-info/hardware-status",
            query: "local_id=AB&operation_code=1",
            token: Some("T"),
            body: None,
        };
        assert_eq!(
            String::from_utf8(head(&get, "192.0.2.1")).unwrap(),
            "GET /api/v2/device-info/hardware-status?local_id=AB&operation_code=1 HTTP/1.1\r\nHost: 192.0.2.1\r\nConnection: close\r\nAuthorization: Bearer T\r\n\r\n"
        );
        let post = Request {
            method: "POST",
            path: "/api/v2/session/",
            query: "",
            token: None,
            body: Some(("application/json; charset=UTF-8", b"{}")),
        };
        assert_eq!(
            String::from_utf8(head(&post, "192.0.2.1")).unwrap(),
            "POST /api/v2/session/ HTTP/1.1\r\nHost: 192.0.2.1\r\nConnection: close\r\nContent-Type: application/json; charset=UTF-8\r\nContent-Length: 2\r\n\r\n{}"
        );
    }

    #[test]
    fn reply_heads() {
        assert_eq!(
            parse_head("HTTP/1.1 200 OK\r\nContent-Length: 12\r\nDate: x"),
            Some((200, Some(12)))
        );
        assert_eq!(
            parse_head("HTTP/1.1 500 Internal Server Error"),
            Some((500, None))
        );
        assert_eq!(parse_head("SSH-2.0-x"), None);
        assert_eq!(parse_head("HTTP/1.1 200 OK\r\nContent-Length: x"), None);
    }
}
