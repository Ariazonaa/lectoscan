//! The eSCL HTTP server: `/eSCL/ScannerCapabilities`, `/eSCL/ScannerStatus`, `/eSCL/ScanJobs`
//! with `NextDocument` and `DELETE`, and the icon. Nothing else is served: no saved files, no
//! settings. Connections from outside the local network are refused unless allowed.

use std::convert::Infallible;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use http_body_util::{BodyExt, Limited};
use hyper::body::{Bytes, Frame, Incoming, SizeHint};
use hyper::header::{CONTENT_TYPE, HOST, LOCATION, ORIGIN, RETRY_AFTER};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::jobs::{Busy, Jobs, Next, Sent};
use crate::xml::{self, Device, Refusal};

/// Largest scan settings document read.
const MAX_BODY: usize = 64 * 1024;
/// How long a `NextDocument` request waits for a running scan before it says "not yet".
pub const LONG_POLL: Duration = Duration::from_secs(60);
/// Longest wait for a client's request header or body.
const CLIENT_WAIT: Duration = Duration::from_secs(10);
/// Connections served at once; more wait until one ends.
const MAX_CONNECTIONS: usize = 32;
/// How often jobs nobody fetches are looked for.
const EXPIRE_EVERY: Duration = Duration::from_secs(30);
/// The app icon, offered to clients.
const ICON: &[u8] = include_bytes!("../../../apps/lectoscan/src-tauri/icons/128x128.png");

/// What the server answers with.
pub struct Site {
    pub jobs: Arc<Jobs>,
    /// Make and model, as clients show it.
    pub name: String,
    pub uuid: String,
    /// How long `NextDocument` waits for a running scan.
    pub long_poll: Duration,
}

/// How much of an answer goes to the connection at once.
const PIECE: usize = 32 * 1024;
/// How much a connection may hold on its way: what is in there counts as sent.
const ON_ITS_WAY: usize = 128 * 1024;

/// An answer's body, sent in pieces so that a client that goes away in the middle is noticed.
pub struct Body {
    left: Bytes,
    sent: Option<Sent>,
}

impl hyper::body::Body for Body {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        if self.left.is_empty() {
            return Poll::Ready(None);
        }
        let n = self.left.len().min(PIECE);
        let piece = self.left.split_to(n);
        if self.left.is_empty()
            && let Some(sent) = self.sent.take()
        {
            sent.whole();
        }
        Poll::Ready(Some(Ok(Frame::data(piece))))
    }

    fn is_end_stream(&self) -> bool {
        self.left.is_empty()
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.left.len() as u64)
    }
}

fn reply(status: StatusCode, kind: Option<&str>, body: impl Into<Bytes>) -> Response<Body> {
    let mut r = Response::new(Body {
        left: body.into(),
        sent: None,
    });
    *r.status_mut() = status;
    if let Some(kind) = kind
        && let Ok(v) = kind.parse()
    {
        r.headers_mut().insert(CONTENT_TYPE, v);
    }
    r
}

fn empty(status: StatusCode) -> Response<Body> {
    reply(status, None, Bytes::new())
}

fn busy() -> Response<Body> {
    let mut r = empty(StatusCode::SERVICE_UNAVAILABLE);
    r.headers_mut().insert(RETRY_AFTER, 2.into());
    r
}

/// Whether `ip` is in the network of one of `nets` (address, prefix length).
pub fn in_networks(ip: IpAddr, nets: &[(IpAddr, u8)]) -> bool {
    nets.iter().any(|(net, len)| match (ip, net) {
        (IpAddr::V4(a), IpAddr::V4(n)) => {
            let len = u32::from((*len).min(32));
            let mask = u32::MAX.checked_shl(32 - len).unwrap_or(0);
            u32::from(a) & mask == u32::from(*n) & mask
        }
        (IpAddr::V6(a), IpAddr::V6(n)) => {
            let len = u32::from((*len).min(128));
            let mask = u128::MAX.checked_shl(128 - len).unwrap_or(0);
            u128::from(a) & mask == u128::from(*n) & mask
        }
        _ => false,
    })
}

/// Whether `ip` is a local network address: private IPv4 ranges, link-local, loopback, IPv6
/// unique local; or in the network of one of `nets` (this machine's own, so a home network with
/// public IPv6 addresses works too).
pub fn local_source(ip: IpAddr, nets: &[(IpAddr, u8)]) -> bool {
    let ip = ip.to_canonical();
    let private = match ip {
        IpAddr::V4(a) => a.is_private() || a.is_link_local() || a.is_loopback(),
        IpAddr::V6(a) => a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local(),
    };
    private || in_networks(ip, nets)
}

/// Whether `ip` is on the local network now (see [`local_source`]).
pub fn is_local(ip: IpAddr) -> bool {
    local_source(ip, &own_networks())
}

/// The networks of this machine's interfaces (address, prefix length).
fn own_networks() -> Vec<(IpAddr, u8)> {
    if_addrs::get_if_addrs()
        .map(|list| {
            list.into_iter()
                .map(|i| match i.addr {
                    if_addrs::IfAddr::V4(a) => (IpAddr::V4(a.ip), a.prefixlen),
                    if_addrs::IfAddr::V6(a) => (IpAddr::V6(a.ip), a.prefixlen),
                })
                // a network of everything is no local network
                .filter(|(_, len)| *len > 0)
                .collect()
        })
        .unwrap_or_default()
}

/// Name endings of home networks (the router's local names) taken as `Host`.
const LOCAL_SUFFIXES: [&str; 8] = [
    ".local",
    ".lan",
    ".home",
    ".home.arpa",
    ".internal",
    ".localdomain",
    ".intranet",
    ".fritz.box",
];

/// Whether a `Host` header names this machine the way local clients do: by address, by a
/// single-label name, or by a name of the local network (`.local` and the like). Any other DNS
/// name is refused: it would be a public name pointed at a local address (DNS rebinding).
pub fn local_host(host: &str) -> bool {
    if host.is_empty() || !host.chars().all(|c| c.is_ascii_graphic()) {
        return false;
    }
    // without the port; an IPv6 address comes in brackets
    let name = if let Some(rest) = host.strip_prefix('[') {
        return rest
            .split_once(']')
            // a link-local address may carry its zone (`%25eth0`)
            .is_some_and(|(ip, _)| {
                ip.split_once('%')
                    .map_or(ip, |(ip, _)| ip)
                    .parse::<Ipv6Addr>()
                    .is_ok()
            });
    } else {
        host.rsplit_once(':').map_or(host, |(n, _)| n)
    };
    if name.parse::<IpAddr>().is_ok() {
        return true;
    }
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    !name.is_empty() && (!name.contains('.') || LOCAL_SUFFIXES.iter().any(|s| name.ends_with(s)))
}

/// The job id in `/eSCL/ScanJobs/<id>` and what follows it.
fn job_path(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix("/eSCL/ScanJobs/")?;
    let (id, tail) = rest.split_once('/').unwrap_or((rest, ""));
    (!id.is_empty()).then_some((id, tail))
}

impl Site {
    fn device(&self, host: Option<&str>) -> Device {
        Device {
            make_and_model: self.name.clone(),
            uuid: self.uuid.clone(),
            icon: host.map(|h| format!("http://{h}/eSCL/icon.png")),
            duplex: self.jobs.duplex(),
        }
    }

    /// Answers one request.
    pub async fn handle(&self, req: Request<Incoming>) -> Response<Body> {
        // eSCL clients are no web browsers: a request a web page makes (it carries an Origin)
        // must not start scans or read them, also not through a DNS name that points here
        if req.headers().contains_key(ORIGIN) {
            return empty(StatusCode::FORBIDDEN);
        }
        let host = match req.headers().get(HOST).map(|h| h.to_str()) {
            None => None,
            Some(Ok(h)) if local_host(h) => Some(h.to_owned()),
            Some(_) => return empty(StatusCode::FORBIDDEN),
        };
        let path = req.uri().path().to_owned();
        let method = req.method().clone();
        match path.as_str() {
            "/eSCL/ScannerStatus" => self.jobs.client_asked(),
            // the icon: a client shows the scanner in its list
            "/eSCL/ScannerCapabilities" | "/eSCL/ScanJobs" | "/eSCL/icon.png" => {
                self.jobs.client_used()
            }
            p if job_path(p).is_some() => self.jobs.client_used(),
            _ => {}
        }
        match (method, path.as_str()) {
            (Method::GET, "/eSCL/ScannerCapabilities") => reply(
                StatusCode::OK,
                Some("text/xml"),
                xml::capabilities(&self.device(host.as_deref())),
            ),
            (Method::GET, "/eSCL/ScannerStatus") => reply(
                StatusCode::OK,
                Some("text/xml"),
                xml::status(&self.jobs.status()),
            ),
            (Method::GET, "/eSCL/icon.png") => reply(StatusCode::OK, Some("image/png"), ICON),
            (Method::POST, "/eSCL/ScanJobs") => self.new_job(req, host.as_deref()).await,
            (method, p) => match job_path(p) {
                Some((id, "NextDocument")) if method == Method::GET => {
                    match self.jobs.next_document(id, self.long_poll).await {
                        Next::Document(bytes, format, sent) => {
                            let mut r = reply(StatusCode::OK, Some(format.mime()), bytes);
                            r.body_mut().sent = Some(sent);
                            r
                        }
                        Next::End | Next::Unknown => empty(StatusCode::NOT_FOUND),
                        Next::NotYet => busy(),
                        Next::Failed(_) => empty(StatusCode::INTERNAL_SERVER_ERROR),
                    }
                }
                Some((id, "")) if method == Method::DELETE => {
                    if self.jobs.cancel(id) {
                        empty(StatusCode::OK)
                    } else {
                        empty(StatusCode::NOT_FOUND)
                    }
                }
                Some(_) => empty(StatusCode::NOT_FOUND),
                None if matches!(
                    p,
                    "/eSCL/ScannerCapabilities"
                        | "/eSCL/ScannerStatus"
                        | "/eSCL/ScanJobs"
                        | "/eSCL/icon.png"
                ) =>
                {
                    empty(StatusCode::METHOD_NOT_ALLOWED)
                }
                None => empty(StatusCode::NOT_FOUND),
            },
        }
    }

    async fn new_job(&self, req: Request<Incoming>, host: Option<&str>) -> Response<Body> {
        let read = tokio::time::timeout(
            CLIENT_WAIT,
            Limited::new(req.into_body(), MAX_BODY).collect(),
        );
        let body = match read.await {
            Ok(Ok(b)) => b.to_bytes(),
            Ok(Err(_)) => return empty(StatusCode::PAYLOAD_TOO_LARGE),
            Err(_) => return empty(StatusCode::REQUEST_TIMEOUT),
        };
        let Ok(text) = std::str::from_utf8(&body) else {
            return empty(StatusCode::BAD_REQUEST);
        };
        let settings = match xml::parse_settings(text) {
            Ok(s) => s,
            Err(Refusal::Malformed(e)) => {
                self.jobs
                    .log()
                    .warn(format!("eSCL: unreadable scan settings: {e}"));
                return empty(StatusCode::BAD_REQUEST);
            }
            Err(Refusal::Unsupported(e)) => {
                self.jobs
                    .log()
                    .warn(format!("eSCL: scan settings refused: {e}"));
                return empty(StatusCode::CONFLICT);
            }
        };
        match self.jobs.create(settings).await {
            Ok(id) => {
                let path = format!("/eSCL/ScanJobs/{id}");
                let location = match host {
                    Some(h) => format!("http://{h}{path}"),
                    None => path,
                };
                let mut r = empty(StatusCode::CREATED);
                if let Ok(v) = location.parse() {
                    r.headers_mut().insert(LOCATION, v);
                }
                r
            }
            Err(Busy::Scanning) => {
                self.jobs
                    .log()
                    .info("eSCL: scan job refused, a scan runs already");
                busy()
            }
            Err(Busy::Unavailable) => {
                self.jobs
                    .log()
                    .info("eSCL: scan job refused, the scanner is not reachable");
                busy()
            }
        }
    }
}

/// Opens the listening socket: on `bind`, or on every address (IPv6 and IPv4 on one socket,
/// IPv4 only where IPv6 is off). `port` 0 takes a free port.
pub fn listen(bind: Option<IpAddr>, port: u16) -> std::io::Result<TcpListener> {
    use socket2::{Domain, Protocol, Socket, Type};
    let open = |addr: SocketAddr, dual: bool| -> std::io::Result<TcpListener> {
        let s = Socket::new(Domain::for_address(addr), Type::STREAM, Some(Protocol::TCP))?;
        if dual {
            s.set_only_v6(false)?;
        }
        #[cfg(unix)]
        s.set_reuse_address(true)?;
        s.bind(&addr.into())?;
        s.listen(64)?;
        s.set_nonblocking(true)?;
        TcpListener::from_std(s.into())
    };
    match bind {
        Some(ip) => open(SocketAddr::new(ip, port), false),
        None => open(
            SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), port),
            true,
        )
        .or_else(|_| {
            open(
                SocketAddr::new(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED), port),
                false,
            )
        }),
    }
}

/// Serves `site` on `listener` until `stop` turns true; open connections end with it.
/// `any_source` lets connections from outside the local network in.
pub async fn serve(
    listener: TcpListener,
    site: Arc<Site>,
    any_source: bool,
    mut stop: watch::Receiver<bool>,
) {
    let mut conns = JoinSet::new();
    let mut expire = tokio::time::interval(EXPIRE_EVERY);
    let mut refused_logged = false;
    loop {
        tokio::select! {
            _ = stop.wait_for(|s| *s) => break,
            _ = expire.tick() => site.jobs.expire(),
            // finished connections are collected here
            Some(_) = conns.join_next(), if !conns.is_empty() => {}
            accepted = listener.accept(), if conns.len() < MAX_CONNECTIONS => {
                let Ok((stream, peer)) = accepted else {
                    continue;
                };
                if !any_source && !local_source(peer.ip(), &own_networks()) {
                    // the address itself stays out of the log
                    if !refused_logged {
                        site.jobs.log().warn(
                            "eSCL: refused a connection from outside the local network",
                        );
                        refused_logged = true;
                    }
                    drop(stream);
                    continue;
                }
                let _ = socket2::SockRef::from(&stream).set_send_buffer_size(ON_ITS_WAY);
                let site = site.clone();
                conns.spawn(async move {
                    let svc = hyper::service::service_fn(move |req| {
                        let site = site.clone();
                        async move { Ok::<_, Infallible>(site.handle(req).await) }
                    });
                    // a client that sends nothing (or trickles) is cut off; an idle kept-alive
                    // connection too
                    let _ = hyper::server::conn::http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(CLIENT_WAIT)
                        .keep_alive(true)
                        .serve_connection(TokioIo::new(stream), svc)
                        .await;
                });
            }
        }
    }
    conns.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn local_sources() {
        for a in [
            "192.168.1.20",
            "10.1.2.3",
            "172.16.0.9",
            "169.254.1.1",
            "127.0.0.1",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:192.168.1.20",
        ] {
            assert!(local_source(ip(a), &[]), "{a}");
        }
        for a in ["8.8.8.8", "100.64.0.1", "2001:db8::1", "::ffff:8.8.8.8"] {
            assert!(!local_source(ip(a), &[]), "{a}");
        }
        // a home network with public IPv6 addresses: this machine's own prefix counts
        let own = [(ip("2001:db8:1:2::10"), 64), (ip("198.51.100.7"), 24)];
        assert!(local_source(ip("2001:db8:1:2::99"), &own));
        assert!(!local_source(ip("2001:db8:1:3::99"), &own));
        assert!(local_source(ip("198.51.100.200"), &own));
        assert!(!local_source(ip("198.51.101.1"), &own));
    }

    #[test]
    fn local_host_names() {
        for h in [
            "192.0.2.10:8080",
            "192.0.2.10",
            "[fe80::1]:8080",
            "[fe80::1%25eth0]:8080",
            "[2001:db8::1]",
            "lectoscan-4f1c2d3e.local:8080",
            "lectoscan-4f1c2d3e.local.:8080",
            "raspberrypi:8080",
            "nas.fritz.box:8080",
            "server.home.arpa",
            "Scanner.LAN",
        ] {
            assert!(local_host(h), "{h}");
        }
        for h in [
            "",
            "evil.example.com:8080",
            "192.0.2.10.nip.io:8080",
            "[not-an-address]:8080",
            "local.example.org",
            "bad host",
        ] {
            assert!(!local_host(h), "{h}");
        }
    }

    #[test]
    fn job_paths() {
        assert_eq!(
            job_path("/eSCL/ScanJobs/abc/NextDocument"),
            Some(("abc", "NextDocument"))
        );
        assert_eq!(job_path("/eSCL/ScanJobs/abc"), Some(("abc", "")));
        assert_eq!(job_path("/eSCL/ScanJobs/"), None);
        assert_eq!(job_path("/eSCL/ScannerStatus"), None);
    }
}
