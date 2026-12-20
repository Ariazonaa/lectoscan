//! A small MQTT 3.1.1 client: what Lectoscan needs and nothing more. Connect (clean session, last
//! will, user and password, plain TCP or TLS), publish with QoS 0 or 1, subscribe, keep alive,
//! disconnect. Incoming messages with QoS 1 are acknowledged; QoS 2 is never asked for.
//!
//! Own code instead of a client crate: the pure-Rust crates bring an old certificate check
//! (`rustls-webpki` 0.102, open advisories) even when TLS is set up from outside. Here TLS is the
//! app's own rustls with the system's certificate store (see [`super::tls_config`]).

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Longest wait for the broker to take the connection.
const CONNECT_WAIT: Duration = Duration::from_secs(10);
/// Longest wait for one packet to be written.
const WRITE_WAIT: Duration = Duration::from_secs(10);
/// Largest packet read: discovery messages of other programs can be a few kilobytes.
pub const MAX_PACKET: usize = 1 << 20;

/// How to connect.
#[derive(Clone)]
pub struct Options {
    pub host: String,
    pub port: u16,
    /// TLS with this setup; `None`: plain TCP.
    pub tls: Option<Arc<rustls::ClientConfig>>,
    pub client_id: String,
    pub user: Option<String>,
    pub password: Option<String>,
    /// The last will: topic, message, retained (QoS 1).
    pub will: Option<(String, Vec<u8>, bool)>,
    pub keep_alive: Duration,
}

/// A packet from the broker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    Publish {
        topic: String,
        payload: Vec<u8>,
        retain: bool,
        qos: u8,
        id: Option<u16>,
    },
    /// Any other packet (acknowledgements, ping answers).
    Other(u8),
}

/// Plain TCP or TLS.
trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

type Stream = Box<dyn Io>;

/// An open connection. Dropping it closes the socket without a word (the broker then sends the
/// last will); [`Conn::disconnect`] says goodbye first.
pub struct Conn {
    writer: WriteHalf<Stream>,
    incoming: mpsc::Receiver<Result<Incoming, String>>,
    reader: JoinHandle<()>,
    next_id: u16,
}

impl Drop for Conn {
    fn drop(&mut self) {
        // the read half keeps the socket open until its task ends
        self.reader.abort();
    }
}

/// Appends MQTT's remaining length (1 to 4 bytes).
fn put_length(out: &mut Vec<u8>, mut n: usize) {
    loop {
        let mut b = (n % 128) as u8;
        n /= 128;
        if n > 0 {
            b |= 0x80;
        }
        out.push(b);
        if n == 0 {
            break;
        }
    }
}

/// Appends a length-prefixed field (a UTF-8 string or binary data).
fn put_field(out: &mut Vec<u8>, s: &[u8]) -> Result<(), String> {
    let len = u16::try_from(s.len()).map_err(|_| "MQTT: a field is longer than 65535 bytes")?;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(s);
    Ok(())
}

/// A whole packet: the fixed header byte, the remaining length, `body`.
fn packet(first: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 5);
    out.push(first);
    put_length(&mut out, body.len());
    out.extend_from_slice(body);
    out
}

/// The CONNECT packet for `o`.
pub fn connect_packet(o: &Options) -> Result<Vec<u8>, String> {
    let mut flags = 0x02u8; // clean session
    if let Some((_, _, retain)) = &o.will {
        flags |= 0x04 | 0x08; // will, QoS 1
        if *retain {
            flags |= 0x20;
        }
    }
    if o.user.is_some() {
        flags |= 0x80;
        if o.password.is_some() {
            flags |= 0x40;
        }
    }
    let keep = u16::try_from(o.keep_alive.as_secs()).unwrap_or(u16::MAX);
    let mut body = Vec::new();
    put_field(&mut body, b"MQTT")?;
    body.push(4);
    body.push(flags);
    body.extend_from_slice(&keep.to_be_bytes());
    put_field(&mut body, o.client_id.as_bytes())?;
    if let Some((topic, message, _)) = &o.will {
        put_field(&mut body, topic.as_bytes())?;
        put_field(&mut body, message)?;
    }
    if let Some(user) = &o.user {
        put_field(&mut body, user.as_bytes())?;
        if let Some(pw) = &o.password {
            put_field(&mut body, pw.as_bytes())?;
        }
    }
    Ok(packet(0x10, &body))
}

/// A PUBLISH packet; `id` is needed for QoS 1.
pub fn publish_packet(
    topic: &str,
    payload: &[u8],
    retain: bool,
    id: Option<u16>,
) -> Result<Vec<u8>, String> {
    let mut first = 0x30u8;
    if retain {
        first |= 0x01;
    }
    let mut body = Vec::with_capacity(topic.len() + payload.len() + 4);
    put_field(&mut body, topic.as_bytes())?;
    if let Some(id) = id {
        first |= 0x02;
        body.extend_from_slice(&id.to_be_bytes());
    }
    body.extend_from_slice(payload);
    Ok(packet(first, &body))
}

/// A SUBSCRIBE packet for `topics`, each with QoS 1 at most.
pub fn subscribe_packet(id: u16, topics: &[String]) -> Result<Vec<u8>, String> {
    let mut body = id.to_be_bytes().to_vec();
    for t in topics {
        put_field(&mut body, t.as_bytes())?;
        body.push(1);
    }
    Ok(packet(0x82, &body))
}

/// Reads one packet: (fixed header byte, body).
pub async fn read_packet<R: AsyncRead + Unpin>(r: &mut R) -> Result<(u8, Vec<u8>), String> {
    let first = r.read_u8().await.map_err(|e| format!("MQTT: {e}"))?;
    let mut len = 0usize;
    let mut shift = 0;
    loop {
        let b = r.read_u8().await.map_err(|e| format!("MQTT: {e}"))?;
        len |= usize::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            break;
        }
        shift += 7;
        if shift > 21 {
            return Err("MQTT: broken packet length".into());
        }
    }
    if len > MAX_PACKET {
        return Err(format!("MQTT: a packet of {len} bytes is too large"));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)
        .await
        .map_err(|e| format!("MQTT: {e}"))?;
    Ok((first, body))
}

/// Reads a PUBLISH body.
pub fn parse_publish(first: u8, body: &[u8]) -> Result<Incoming, String> {
    let short = || "MQTT: short PUBLISH".to_owned();
    let len = usize::from(u16::from_be_bytes([
        *body.first().ok_or_else(short)?,
        *body.get(1).ok_or_else(short)?,
    ]));
    let topic = body.get(2..2 + len).ok_or_else(short)?;
    let topic = String::from_utf8(topic.to_vec()).map_err(|_| "MQTT: topic is no UTF-8")?;
    let qos = (first >> 1) & 0x03;
    let mut rest = 2 + len;
    let id = if qos > 0 {
        let id = u16::from_be_bytes([
            *body.get(rest).ok_or_else(short)?,
            *body.get(rest + 1).ok_or_else(short)?,
        ]);
        rest += 2;
        Some(id)
    } else {
        None
    };
    Ok(Incoming::Publish {
        topic,
        payload: body.get(rest..).ok_or_else(short)?.to_vec(),
        retain: first & 0x01 != 0,
        qos,
        id,
    })
}

/// What a packet read by [`read_packet`] is: a PUBLISH, read whole, or another packet by type.
pub fn decode(first: u8, body: &[u8]) -> Result<Incoming, String> {
    if first >> 4 == 3 {
        parse_publish(first, body)
    } else {
        Ok(Incoming::Other(first >> 4))
    }
}

/// Why the broker refused the connection (CONNACK return code).
fn refusal(code: u8) -> String {
    match code {
        1 => "the broker does not speak MQTT 3.1.1".into(),
        2 => "the broker refused the client id".into(),
        3 => "the broker is not available".into(),
        4 => "wrong user name or password".into(),
        5 => "not allowed to connect".into(),
        c => format!("refused (code {c})"),
    }
}

impl Conn {
    /// Connects and waits for the broker to take the connection.
    pub async fn connect(o: &Options) -> Result<Conn, String> {
        let open = async {
            let tcp = TcpStream::connect((o.host.as_str(), o.port))
                .await
                .map_err(|e| format!("cannot reach {}:{}: {e}", o.host, o.port))?;
            let _ = tcp.set_nodelay(true);
            let stream: Stream = match &o.tls {
                None => Box::new(tcp),
                Some(cfg) => {
                    let name = rustls::pki_types::ServerName::try_from(o.host.clone())
                        .map_err(|e| format!("TLS: {e}"))?;
                    let tls = tokio_rustls::TlsConnector::from(cfg.clone())
                        .connect(name, tcp)
                        .await
                        .map_err(|e| format!("TLS: {e}"))?;
                    Box::new(tls)
                }
            };
            let (mut read, mut write) = tokio::io::split(stream);
            write
                .write_all(&connect_packet(o)?)
                .await
                .map_err(|e| format!("MQTT: {e}"))?;
            let (first, body) = read_packet(&mut read).await?;
            if first >> 4 != 2 || body.len() < 2 {
                return Err("the server does not answer as an MQTT broker".to_owned());
            }
            if body[1] != 0 {
                return Err(refusal(body[1]));
            }
            Ok((read, write))
        };
        let (read, writer) = tokio::time::timeout(CONNECT_WAIT, open)
            .await
            .map_err(|_| format!("{}:{} did not answer in time", o.host, o.port))??;
        let (tx, incoming) = mpsc::channel(256);
        let reader = tokio::spawn(read_loop(read, tx));
        Ok(Conn {
            writer,
            incoming,
            reader,
            next_id: 1,
        })
    }

    fn id(&mut self) -> u16 {
        let id = self.next_id;
        self.next_id = self.next_id.checked_add(1).unwrap_or(1);
        id
    }

    async fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        tokio::time::timeout(WRITE_WAIT, self.writer.write_all(bytes))
            .await
            .map_err(|_| "MQTT: the broker takes nothing".to_owned())?
            .map_err(|e| format!("MQTT: {e}"))
    }

    /// Publishes with QoS 1 (the broker's acknowledgement is not waited for).
    pub async fn publish(
        &mut self,
        topic: &str,
        payload: &[u8],
        retain: bool,
    ) -> Result<(), String> {
        let id = self.id();
        self.write(&publish_packet(topic, payload, retain, Some(id))?)
            .await
    }

    pub async fn subscribe(&mut self, topics: &[String]) -> Result<(), String> {
        let id = self.id();
        self.write(&subscribe_packet(id, topics)?).await
    }

    /// Acknowledges a message received with QoS 1.
    pub async fn ack(&mut self, id: u16) -> Result<(), String> {
        let [a, b] = id.to_be_bytes();
        self.write(&[0x40, 0x02, a, b]).await
    }

    pub async fn ping(&mut self) -> Result<(), String> {
        self.write(&[0xC0, 0x00]).await
    }

    /// The next packet from the broker; `None` or an error when the connection is gone.
    /// Cancel-safe (for `select!`).
    pub async fn recv(&mut self) -> Option<Result<Incoming, String>> {
        self.incoming.recv().await
    }

    /// Says goodbye: the broker does not send the last will.
    pub async fn disconnect(mut self) {
        let _ = self.write(&[0xE0, 0x00]).await;
        let _ = self.writer.shutdown().await;
    }
}

/// Reads packets until the connection ends; the last item says why.
async fn read_loop(mut read: ReadHalf<Stream>, tx: mpsc::Sender<Result<Incoming, String>>) {
    loop {
        let item = match read_packet(&mut read).await {
            Ok((first, body)) => decode(first, &body),
            Err(e) => Err(e),
        };
        let end = item.is_err();
        if tx.send(item).await.is_err() || end {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_are_written_as_mqtt_wants() {
        let enc = |n| {
            let mut v = Vec::new();
            put_length(&mut v, n);
            v
        };
        assert_eq!(enc(0), [0x00]);
        assert_eq!(enc(127), [0x7f]);
        assert_eq!(enc(128), [0x80, 0x01]);
        assert_eq!(enc(16_383), [0xff, 0x7f]);
        assert_eq!(enc(16_384), [0x80, 0x80, 0x01]);
        assert_eq!(enc(2_097_152), [0x80, 0x80, 0x80, 0x01]);
    }

    #[test]
    fn connect_carries_the_will_and_the_login() {
        let o = Options {
            host: "broker.example".into(),
            port: 1883,
            tls: None,
            client_id: "lectoscan-4f1c2d3e".into(),
            user: Some("u".into()),
            password: Some("p".into()),
            will: Some((
                "lectoscan/4f1c2d3e/availability".into(),
                b"offline".to_vec(),
                true,
            )),
            keep_alive: Duration::from_secs(30),
        };
        let p = connect_packet(&o).unwrap();
        assert_eq!(p[0], 0x10);
        let body = &p[2..];
        assert_eq!(&body[..7], b"\x00\x04MQTT\x04");
        assert_eq!(body[7], 0x80 | 0x40 | 0x20 | 0x08 | 0x04 | 0x02);
        assert_eq!(&body[8..10], &30u16.to_be_bytes());
        let tail = &body[10..];
        assert!(tail.windows(7).any(|w| w == b"offline"));
        assert!(tail.ends_with(b"\x00\x01u\x00\x01p"));
        assert_eq!(usize::from(p[1]), body.len());
        let anonymous = connect_packet(&Options {
            user: None,
            password: None,
            will: None,
            ..o
        })
        .unwrap();
        assert_eq!(anonymous[2 + 7], 0x02);
    }

    #[test]
    fn publish_round_trips() {
        let p = publish_packet("a/b", b"{\"x\":1}", true, Some(7)).unwrap();
        assert_eq!(p[0], 0x33);
        let got = parse_publish(p[0], &p[2..]).unwrap();
        assert_eq!(
            got,
            Incoming::Publish {
                topic: "a/b".into(),
                payload: b"{\"x\":1}".to_vec(),
                retain: true,
                qos: 1,
                id: Some(7),
            }
        );
        let q0 = publish_packet("t", b"", false, None).unwrap();
        assert_eq!(q0, [0x30, 0x03, 0x00, 0x01, b't']);
        assert!(parse_publish(0x30, &[0x00, 0x05, b'a']).is_err());
    }

    #[test]
    fn subscribe_asks_for_qos_1() {
        let p = subscribe_packet(9, &["a/+".into(), "b/#".into()]).unwrap();
        assert_eq!(
            p,
            [
                0x82, 0x0e, 0x00, 0x09, 0x00, 0x03, b'a', b'/', b'+', 0x01, 0x00, 0x03, b'b', b'/',
                b'#', 0x01
            ]
        );
    }

    #[tokio::test]
    async fn packets_are_read_whole_and_size_limited() {
        let mut data: &[u8] = &[0x30, 0x03, 0x00, 0x01, b't', 0xD0, 0x00];
        assert_eq!(
            read_packet(&mut data).await.unwrap(),
            (0x30, vec![0, 1, b't'])
        );
        assert_eq!(read_packet(&mut data).await.unwrap(), (0xD0, vec![]));
        assert!(read_packet(&mut data).await.is_err(), "the end");
        let mut huge: &[u8] = &[0x30, 0xff, 0xff, 0xff, 0x7f];
        assert!(
            read_packet(&mut huge)
                .await
                .unwrap_err()
                .contains("too large")
        );
        let mut broken: &[u8] = &[0x30, 0xff, 0xff, 0xff, 0xff, 0x01];
        assert!(read_packet(&mut broken).await.is_err());
    }
}
