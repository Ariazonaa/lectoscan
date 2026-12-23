//! The PaddleOCR models for the desktop app: a second text recognition the user can choose in the
//! settings (see `lectoscan_doc::paddle`). They do not come with the app: a click fetches them
//! once, 13 MB, into the app's folder. Each file must have the known size and SHA-256, so what
//! arrives is exactly what was tested, whoever hands it out.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use lectoscan_doc::paddle::{DETECTOR, RECOGNIZER};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// The models' folder in the app's own.
pub const DIR: &str = "paddle";
/// The longest wait for a connection or for more of a file.
const PATIENCE: Duration = Duration::from_secs(30);

/// A file to fetch.
#[derive(Debug, Clone)]
pub struct ModelFile {
    /// Its name in the folder.
    pub name: &'static str,
    /// Where it comes from.
    pub url: String,
    /// Its size.
    pub bytes: u64,
    /// Its SHA-256 in lower-case hex.
    pub sha256: &'static str,
}

/// The models: PP-OCRv5 for Latin script (Apache-2.0) as ONNX files from RapidOCR, the same as in
/// the Docker image.
pub fn files() -> [ModelFile; 2] {
    let at = |path: &str| {
        format!(
            "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/{path}"
        )
    };
    [
        ModelFile {
            name: DETECTOR,
            url: at("det/ch_PP-OCRv5_det_mobile.onnx"),
            bytes: 4_819_576,
            sha256: "4d97c44a20d30a81aad087d6a396b08f786c4635742afc391f6621f5c6ae78ae",
        },
        ModelFile {
            name: RECOGNIZER,
            url: at("rec/latin_PP-OCRv5_rec_mobile.onnx"),
            bytes: 7_904_513,
            sha256: "b20bd37c168a570f583afbc8cd7925603890efbcdc000a59e22c269d160b5f5a",
        },
    ]
}

/// What the settings show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Info {
    /// The models are here.
    pub ready: bool,
    /// They read the text now.
    pub active: bool,
}

/// Why the models were not fetched.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// No connection, or it broke.
    #[error("{0}")]
    Network(String),
    /// The server sent something else.
    #[error("{0}: not the expected file")]
    Unexpected(&'static str),
    /// The folder cannot be written.
    #[error("{0}")]
    Disk(String),
}

/// The models' folder.
#[derive(Debug, Clone)]
pub struct TextModels {
    dir: PathBuf,
}

impl TextModels {
    /// The folder below the app's folder `base`.
    pub fn new(base: &Path) -> TextModels {
        TextModels {
            dir: base.join(DIR),
        }
    }

    /// The folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Whether every file is there in full.
    pub fn ready(&self) -> bool {
        files().iter().all(|f| {
            std::fs::metadata(self.dir.join(f.name))
                .is_ok_and(|m| m.is_file() && m.len() == f.bytes)
        })
    }

    /// Fetches `files`; `progress` hears the bytes done and the bytes in all. A file takes its
    /// place only once it is whole and right; on an error nothing half-done stays.
    pub async fn fetch(
        &self,
        client: &reqwest::Client,
        files: &[ModelFile],
        mut progress: impl FnMut(u64, u64),
    ) -> Result<(), Error> {
        let disk = |e: std::io::Error| Error::Disk(e.to_string());
        std::fs::create_dir_all(&self.dir).map_err(disk)?;
        let total = files.iter().map(|f| f.bytes).sum();
        let mut done = 0;
        for f in files {
            let part = self.dir.join(format!("{}.part", f.name));
            let got = fetch_one(client, f, &part, |n| {
                done += n;
                progress(done, total);
            })
            .await
            .and_then(|()| std::fs::rename(&part, self.dir.join(f.name)).map_err(disk));
            if got.is_err() {
                let _ = std::fs::remove_file(&part);
                let _ = std::fs::remove_dir(&self.dir);
                return got;
            }
        }
        Ok(())
    }

    /// Deletes the models; a file of someone else in the folder stays.
    pub fn remove(&self) -> std::io::Result<()> {
        for f in files() {
            match std::fs::remove_file(self.dir.join(f.name)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        let _ = std::fs::remove_dir(&self.dir);
        Ok(())
    }
}

/// The HTTP client for the models: encrypted only, also where the server sends it on to.
pub(crate) fn client() -> Result<reqwest::Client, Error> {
    crate::paperless::crypto();
    reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::limited(5))
        .connect_timeout(PATIENCE)
        .read_timeout(PATIENCE)
        .user_agent("Lectoscan")
        .build()
        .map_err(network)
}

/// The reason without the address.
fn network(e: reqwest::Error) -> Error {
    Error::Network(crate::paperless::request_error(e).to_string())
}

async fn fetch_one(
    client: &reqwest::Client,
    file: &ModelFile,
    to: &Path,
    mut more: impl FnMut(u64),
) -> Result<(), Error> {
    let disk = |e: std::io::Error| Error::Disk(e.to_string());
    let mut answer = client.get(&file.url).send().await.map_err(network)?;
    if !answer.status().is_success() {
        return Err(Error::Network(format!("HTTP {}", answer.status().as_u16())));
    }
    let mut out = std::fs::File::create(to).map_err(disk)?;
    let mut hash = Sha256::new();
    let mut size = 0;
    while let Some(piece) = answer.chunk().await.map_err(network)? {
        size += piece.len() as u64;
        if size > file.bytes {
            return Err(Error::Unexpected(file.name));
        }
        hash.update(&piece);
        out.write_all(&piece).map_err(disk)?;
        more(piece.len() as u64);
    }
    out.sync_all().map_err(disk)?;
    let hex: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if size != file.bytes || hex != file.sha256 {
        return Err(Error::Unexpected(file.name));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A server that answers every request with `body`.
    async fn server(status: &'static str, body: &'static [u8]) -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/model", l.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let mut head = [0; 2048];
                let _ = s.read(&mut head).await;
                let top = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(top.as_bytes()).await;
                let _ = s.write_all(body).await;
            }
        });
        url
    }

    fn folder(tag: &str) -> (TextModels, PathBuf) {
        let d = std::env::temp_dir().join(format!("lectoscan-models-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        (TextModels::new(&d), d)
    }

    fn plain_client() -> reqwest::Client {
        crate::paperless::crypto();
        reqwest::Client::builder().no_proxy().build().unwrap()
    }

    /// The SHA-256 of "abc" (FIPS 180-2).
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn abc(url: String) -> ModelFile {
        ModelFile {
            name: DETECTOR,
            url,
            bytes: 3,
            sha256: ABC,
        }
    }

    #[tokio::test]
    async fn a_right_file_is_kept_and_its_progress_told() {
        let (m, d) = folder("right");
        let file = abc(server("200 OK", b"abc").await);
        let mut told = Vec::new();
        m.fetch(&plain_client(), &[file], |done, all| told.push((done, all)))
            .await
            .unwrap();
        assert_eq!(std::fs::read(m.dir().join(DETECTOR)).unwrap(), b"abc");
        assert_eq!(told.last(), Some(&(3, 3)));
        assert!(!m.ready(), "not the real models");
        m.remove().unwrap();
        assert!(!m.dir().exists());
        m.remove().unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn anything_else_is_refused_and_leaves_nothing() {
        let (m, d) = folder("wrong");
        for body in [&b"abd"[..], b"ab", b"abcd", b""] {
            let file = abc(server("200 OK", body).await);
            assert_eq!(
                m.fetch(&plain_client(), &[file], |_, _| {}).await,
                Err(Error::Unexpected(DETECTOR))
            );
            assert!(!m.dir().exists(), "{body:?}");
        }
        let file = abc(server("404 Not Found", b"abc").await);
        assert_eq!(
            m.fetch(&plain_client(), &[file], |_, _| {}).await,
            Err(Error::Network("HTTP 404".into()))
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn the_real_client_never_goes_without_encryption() {
        let (m, d) = folder("plain");
        let file = abc(server("200 OK", b"abc").await);
        let got = m.fetch(&client().unwrap(), &[file], |_, _| {}).await;
        assert!(matches!(got, Err(Error::Network(_))), "{got:?}");
        assert!(files().iter().all(|f| f.url.starts_with("https://")));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The real files are still where they were (needs the internet, 13 MB):
    /// `cargo test -p lectoscan-app --lib -- --ignored the_real_models`.
    #[tokio::test]
    #[ignore = "downloads 13 MB"]
    async fn the_real_models_can_be_loaded() {
        let (m, d) = folder("real");
        m.fetch(&client().unwrap(), &files(), |_, _| {})
            .await
            .unwrap();
        assert!(m.ready());
        m.remove().unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }
}
