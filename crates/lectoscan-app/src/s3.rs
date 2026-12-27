//! S3 storage as a destination (Amazon S3, MinIO, Garage, Cloudflare R2, Backblaze B2, Wasabi,
//! Hetzner and others): a small client that puts finished files into a bucket.
//!
//! The user gives the service's address, the bucket, a folder in it, an access key and its secret
//! key. Requests are signed with AWS Signature Version 4; the bucket is part of the path, which
//! all of these services understand. An existing file is never replaced: a name that is taken
//! gets `-2`, `-3` and so on, and the upload itself says `If-None-Match: *`. So the key must be
//! allowed to list the bucket and read from it, not only to write.
//!
//! The connection is the one of [`crate::paperless`]: HTTPS unless the user typed `http://`, no
//! proxy, no redirects, timeouts. The secret key never leaves this PC (only signatures made with
//! it) and never appears in an error or the log.

use std::fmt::Write as _;
use std::time::Duration;

use reqwest::header::{CONTENT_TYPE, IF_NONE_MATCH};
use reqwest::{Client, Method, Response, StatusCode, Url};
use ring::{digest, hmac};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::i18n::{t, tf};
use crate::{paperless, webdav};

/// How many names are tried before giving up (`name`, `name-2`, …).
const MAX_NAMES: u32 = 1000;
/// The region signed for when none is given and the address names none.
const DEFAULT_REGION: &str = "us-east-1";
/// So much of an error's text is looked at.
const MAX_ERROR_TEXT: usize = 16 * 1024;

/// Where in S3 a profile saves; the secret key is in the system's credential store.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    /// The service's address (`https://s3.eu-central-1.amazonaws.com`), without the bucket.
    pub url: String,
    /// Empty: read from an Amazon address, else `us-east-1`.
    pub region: String,
    pub bucket: String,
    /// The folder in the bucket (`Scans/Post`), empty for none.
    pub folder: String,
    /// The access key's id (no secret).
    pub key_id: String,
}

/// Why talking to the service failed. The texts are for the log and name no address, bucket,
/// folder or key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("no bucket")]
    NoBucket,
    #[error("the bucket's name cannot be used")]
    BadBucket,
    #[error("no access key")]
    NoKey,
    #[error("no secret key")]
    NoSecret,
    #[error("access key or secret key refused")]
    KeyRefused,
    #[error("the key may not do this (403)")]
    Forbidden,
    #[error("there is no such bucket")]
    BucketMissing,
    #[error("another region")]
    Region,
    #[error("this PC's clock is wrong")]
    Clock,
    #[error("no S3 at this address")]
    NotS3,
    #[error("the address, or the connection: {0}")]
    Server(webdav::Error),
}

impl Error {
    /// See [`paperless::Error::temporary`]; a clock that is wrong is set in the end.
    pub fn temporary(&self) -> bool {
        match self {
            Error::Clock => true,
            Error::Server(e) => e.temporary(),
            _ => false,
        }
    }

    /// Whether the service did not answer at all.
    pub fn away(&self) -> bool {
        matches!(self, Error::Server(e) if e.away())
    }
}

impl From<webdav::Error> for Error {
    fn from(e: webdav::Error) -> Error {
        Error::Server(e)
    }
}

impl From<paperless::Error> for Error {
    fn from(e: paperless::Error) -> Error {
        Error::Server(e.into())
    }
}

/// The message for `e` in the active language.
pub fn error_message(e: &Error) -> String {
    use webdav::Error as W;
    match e {
        Error::NoBucket => t("s3.error.no_bucket"),
        Error::BadBucket => t("s3.error.bad_bucket"),
        Error::NoKey => t("s3.error.no_key"),
        Error::NoSecret => t("s3.error.no_secret"),
        Error::KeyRefused => t("s3.error.key_refused"),
        Error::Forbidden => t("s3.error.forbidden"),
        Error::BucketMissing => t("s3.error.bucket_missing"),
        Error::Region => t("s3.error.region"),
        Error::Clock => t("s3.error.clock"),
        Error::NotS3 => t("s3.error.not_s3"),
        Error::Server(W::NoUrl) => t("s3.error.no_url"),
        Error::Server(W::BadUrl | W::Scheme) => t("s3.error.bad_url"),
        Error::Server(W::Other(d)) => tf("s3.error.other", &[("error", d)]),
        // the server's answers and the connection read the same for both
        Error::Server(e) => webdav::error_message(e),
    }
}

/// Whether the address of `p` asks for plain HTTP (the scans would travel unencrypted).
pub fn is_plain_http(p: &Place) -> bool {
    webdav::is_plain_http(&p.url)
}

impl Place {
    /// `self` with its fields trimmed and the folder written with `/`, when all of them can be
    /// used.
    pub fn checked(&self) -> Result<Place, Error> {
        webdav::base_url(&self.url)?;
        let bucket = self.bucket.trim();
        if bucket.is_empty() {
            return Err(Error::NoBucket);
        }
        let usable = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
        if !(3..=255).contains(&bucket.len()) || !bucket.chars().all(usable) || bucket == "..." {
            return Err(Error::BadBucket);
        }
        if self.key_id.trim().is_empty() {
            return Err(Error::NoKey);
        }
        Ok(Place {
            url: self.url.trim().to_owned(),
            region: self.region.trim().to_owned(),
            bucket: bucket.to_owned(),
            folder: webdav::folder_parts(&self.folder)?.join("/"),
            key_id: self.key_id.trim().to_owned(),
        })
    }

    /// The region to sign for.
    fn region(&self) -> String {
        if !self.region.is_empty() {
            return self.region.clone();
        }
        webdav::host(&self.url)
            .and_then(|h| {
                h.strip_prefix("s3.")
                    .and_then(|h| h.strip_suffix(".amazonaws.com"))
                    .map(str::to_owned)
            })
            .filter(|r| !r.contains('.'))
            .unwrap_or_else(|| DEFAULT_REGION.to_owned())
    }
}

/// Percent-encodes `s` as the signature wants it: all but the unreserved characters.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn hex(b: &[u8]) -> String {
    b.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn sha256(b: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, b).as_ref())
}

fn hmac(key: &[u8], text: &str) -> hmac::Tag {
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), text.as_bytes())
}

/// What one signature is made for.
struct ToSign<'a> {
    method: &'a str,
    host: &'a str,
    /// Encoded.
    path: &'a str,
    /// Encoded and sorted.
    query: &'a str,
    body_hash: &'a str,
    now: OffsetDateTime,
}

/// The `x-amz-date` and `Authorization` headers for `r` (AWS Signature Version 4).
fn sign(r: &ToSign<'_>, region: &str, key_id: &str, secret: &str) -> (String, String) {
    const SIGNED: &str = "host;x-amz-content-sha256;x-amz-date";
    let n = r.now;
    let day = format!("{:04}{:02}{:02}", n.year(), u8::from(n.month()), n.day());
    let at = format!("{day}T{:02}{:02}{:02}Z", n.hour(), n.minute(), n.second());
    let request = format!(
        "{}\n{}\n{}\nhost:{}\nx-amz-content-sha256:{}\nx-amz-date:{at}\n\n{SIGNED}\n{}",
        r.method, r.path, r.query, r.host, r.body_hash, r.body_hash
    );
    let scope = format!("{day}/{region}/s3/aws4_request");
    let text = format!(
        "AWS4-HMAC-SHA256\n{at}\n{scope}\n{}",
        sha256(request.as_bytes())
    );
    let mut key = hmac(format!("AWS4{secret}").as_bytes(), &day);
    for part in [region, "s3", "aws4_request"] {
        key = hmac(key.as_ref(), part);
    }
    let signature = hex(hmac(key.as_ref(), &text).as_ref());
    let auth = format!(
        "AWS4-HMAC-SHA256 Credential={key_id}/{scope}, SignedHeaders={SIGNED}, \
         Signature={signature}"
    );
    (at, auth)
}

/// The text between `<Code>` and `</Code>` of an S3 error.
fn code_of(text: &str) -> &str {
    text.split_once("<Code>")
        .and_then(|(_, r)| r.split_once("</Code>"))
        .map_or("", |(c, _)| c.trim())
}

/// The error an answer with `status` and the S3 error code `code` stands for.
fn answer_error(status: StatusCode, code: &str) -> Error {
    use webdav::Error as W;
    let n = status.as_u16();
    match code {
        "InvalidAccessKeyId" | "SignatureDoesNotMatch" | "InvalidToken" => Error::KeyRefused,
        "RequestTimeTooSkewed" => Error::Clock,
        "NoSuchBucket" => Error::BucketMissing,
        "PermanentRedirect" | "AuthorizationHeaderMalformed" | "IllegalLocationConstraint" => {
            Error::Region
        }
        "EntityTooLarge" => W::TooLarge.into(),
        "QuotaExceeded" | "XMinioStorageFull" => W::Full.into(),
        _ => match n {
            401 => Error::KeyRefused,
            403 => Error::Forbidden,
            404 => Error::BucketMissing,
            413 => W::TooLarge.into(),
            507 => W::Full.into(),
            300..=399 => W::Redirect(n).into(),
            500..=599 => W::Server(n).into(),
            _ => W::Status(n).into(),
        },
    }
}

/// A bucket reached with one key.
pub struct Bucket {
    base: Url,
    host: String,
    /// The bucket's encoded path, without a `/` at the end.
    path: String,
    region: String,
    folder: String,
    key_id: String,
    secret: String,
    client: Client,
}

impl std::fmt::Debug for Bucket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // never the keys, the bucket or the address
        f.write_str("Bucket { .. }")
    }
}

impl Bucket {
    /// The bucket at `place`, with the secret key `secret`; each request ends after `timeout`.
    pub fn new(place: &Place, secret: &str, timeout: Duration) -> Result<Bucket, Error> {
        let p = place.checked()?;
        let secret = secret.trim();
        if secret.is_empty() {
            return Err(Error::NoSecret);
        }
        let base = webdav::base_url(&p.url)?;
        let name = base.host_str().unwrap_or_default();
        Ok(Bucket {
            host: match base.port() {
                Some(port) => format!("{name}:{port}"),
                None => name.to_owned(),
            },
            path: format!("{}{}", base.path(), encode(&p.bucket)),
            region: p.region(),
            folder: p.folder,
            key_id: p.key_id,
            secret: secret.to_owned(),
            client: paperless::client(timeout)?,
            base,
        })
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        query: &str,
        body: Option<&[u8]>,
        more: &[(reqwest::header::HeaderName, &str)],
    ) -> Result<Response, Error> {
        let body_hash = sha256(body.unwrap_or_default());
        let (at, auth) = sign(
            &ToSign {
                method: method.as_str(),
                host: &self.host,
                path,
                query,
                body_hash: &body_hash,
                now: OffsetDateTime::now_utc(),
            },
            &self.region,
            &self.key_id,
            &self.secret,
        );
        let mut url = self.base.clone();
        // encoded already, exactly as signed
        url.set_path(path);
        url.set_query((!query.is_empty()).then_some(query));
        let mut req = self
            .client
            .request(method, url)
            .header("x-amz-content-sha256", body_hash)
            .header("x-amz-date", at)
            .header("authorization", auth);
        for (name, value) in more {
            req = req.header(name, *value);
        }
        if let Some(b) = body {
            req = req.body(b.to_vec());
        }
        Ok(req.send().await.map_err(paperless::request_error)?)
    }

    /// The start of an answer's text.
    async fn text(mut resp: Response) -> String {
        let mut out = Vec::new();
        while out.len() < MAX_ERROR_TEXT
            && let Ok(Some(part)) = resp.chunk().await
        {
            out.extend_from_slice(&part);
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    /// Checks the address, the bucket and the keys by listing one file of the folder.
    pub async fn check(&self) -> Result<(), Error> {
        let prefix = if self.folder.is_empty() {
            String::new()
        } else {
            encode(&format!("{}/", self.folder))
        };
        let query = format!("list-type=2&max-keys=1&prefix={prefix}");
        let resp = self
            .send(Method::GET, &self.path, &query, None, &[])
            .await?;
        let status = resp.status();
        let text = Self::text(resp).await;
        if status.is_success() {
            // a web page answers 200 as well
            return if text.contains("<ListBucketResult") {
                Ok(())
            } else {
                Err(Error::NotS3)
            };
        }
        let code = code_of(&text);
        if code.is_empty() && matches!(status.as_u16(), 400 | 404 | 405) {
            return Err(Error::NotS3);
        }
        Err(answer_error(status, code))
    }

    /// Whether the file at the encoded `path` is there.
    async fn exists(&self, path: &str) -> Result<bool, Error> {
        let status = self.send(Method::HEAD, path, "", None, &[]).await?.status();
        match status {
            s if s.is_success() => Ok(true),
            StatusCode::NOT_FOUND => Ok(false),
            // no text comes with it, and a wrong region is the usual reason
            StatusCode::BAD_REQUEST | StatusCode::MOVED_PERMANENTLY => Err(Error::Region),
            other => Err(answer_error(other, "")),
        }
    }

    /// Puts `data` as `<stem>.<ext>` into the folder, under the next free name when that one is
    /// taken. Returns the file's place in the bucket (`Scans/Brief.pdf`).
    pub async fn upload(&self, stem: &str, ext: &str, data: &[u8]) -> Result<String, Error> {
        self.put(stem, ext, data, None).await
    }

    /// Like [`upload`](Self::upload) for a file that was tried before (see
    /// [`webdav::Server::upload_again`]).
    pub async fn upload_again(
        &self,
        stem: &str,
        ext: &str,
        data: &[u8],
        others: &[String],
    ) -> Result<String, Error> {
        self.put(stem, ext, data, Some(others)).await
    }

    async fn put(
        &self,
        stem: &str,
        ext: &str,
        data: &[u8],
        again: Option<&[String]>,
    ) -> Result<String, Error> {
        let kind = if ext == "pdf" {
            "application/pdf"
        } else {
            "image/jpeg"
        };
        for n in 1..=MAX_NAMES {
            let name = if n == 1 {
                format!("{stem}.{ext}")
            } else {
                format!("{stem}-{n}.{ext}")
            };
            let key = if self.folder.is_empty() {
                name
            } else {
                format!("{}/{name}", self.folder)
            };
            let parts: Vec<String> = key.split('/').map(encode).collect();
            let path = format!("{}/{}", self.path, parts.join("/"));
            // asked first: not every service heeds If-None-Match
            if self.exists(&path).await? {
                if again.is_some_and(|others| !others.contains(&key)) {
                    let there = self.send(Method::GET, &path, "", None, &[]).await?;
                    if there.status().is_success() && paperless::same_content(there, data).await? {
                        return Ok(key);
                    }
                }
                continue;
            }
            let only_new = [(CONTENT_TYPE, kind), (IF_NONE_MATCH, "*")];
            let mut resp = self
                .send(Method::PUT, &path, "", Some(data), &only_new)
                .await?;
            if resp.status() == StatusCode::NOT_IMPLEMENTED {
                // a service that refuses the condition; the name was free a moment ago
                resp = self
                    .send(Method::PUT, &path, "", Some(data), &only_new[..1])
                    .await?;
            }
            let status = resp.status();
            if status.is_success() {
                return Ok(key);
            }
            // taken meanwhile, or somebody is writing it right now
            if matches!(
                status,
                StatusCode::PRECONDITION_FAILED | StatusCode::CONFLICT
            ) {
                continue;
            }
            return Err(answer_error(status, code_of(&Self::text(resp).await)));
        }
        Err(webdav::Error::NamesTaken.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The examples of Amazon's documentation ("Signature Calculations for the Authorization
    /// Header"), with its made-up keys.
    #[test]
    fn signatures_are_those_of_the_documentation() {
        let empty = sha256(b"");
        let now = OffsetDateTime::from_unix_timestamp(1_369_353_600).unwrap();
        for (query, want) in [
            (
                "lifecycle=",
                "fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543",
            ),
            (
                "max-keys=2&prefix=J",
                "34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7",
            ),
        ] {
            let r = ToSign {
                method: "GET",
                host: "examplebucket.s3.amazonaws.com",
                path: "/",
                query,
                body_hash: &empty,
                now,
            };
            let (at, auth) = sign(
                &r,
                "us-east-1",
                "AKIAIOSFODNN7EXAMPLE", // secretguard:allow, Amazon's published example
                "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            );
            assert_eq!(at, "20130524T000000Z");
            assert!(auth.ends_with(&format!("Signature={want}")), "{auth}");
        }
    }

    #[test]
    fn the_region_comes_from_an_amazon_address() {
        let region = |url: &str, given: &str| {
            Place {
                url: url.into(),
                region: given.into(),
                ..Place::default()
            }
            .region()
        };
        let aws = "https://s3.eu-central-1.amazonaws.com";
        assert_eq!(region(aws, ""), "eu-central-1");
        assert_eq!(region(aws, "eu-west-1"), "eu-west-1");
        assert_eq!(region("s3.amazonaws.com", ""), DEFAULT_REGION);
        assert_eq!(region("http://192.0.2.5:9000", ""), DEFAULT_REGION);
        assert_eq!(region("http://192.0.2.5:3900", "garage"), "garage");
    }
}
