//! A made-up network printer with a glass and, if wanted, a feeder for one side; it can behave as
//! difficult ones are reported to. For tests.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// What it does and what was asked of it.
#[derive(Debug, Default)]
pub struct State {
    /// Requests as `GET /path`.
    pub asked: Vec<String>,
    /// What the feeder says (`ScannerAdfLoaded`, …); none: it has no feeder.
    pub feeder: Option<&'static str>,
    /// The JPEGs of the sheets in the feeder, or of the pages laid on the glass one by one.
    pub pages: VecDeque<Vec<u8>>,
    /// The first question for a page is answered with "not yet".
    pub slow: bool,
    /// The connection breaks this often in the middle of a page.
    pub breaks: usize,
    /// It stays silent when it is asked for a page.
    pub silent: bool,
    /// Busy until the job is taken back, also after its last page.
    pub strict: bool,
    /// A job was started and not taken back.
    pub job: bool,
    /// The feeder jams after the last page.
    pub jams: bool,
    /// Pages the running job still has.
    pub left: usize,
}

/// The printer; it ends with the test's runtime.
#[derive(Debug, Clone)]
pub struct Printer {
    state: Arc<Mutex<State>>,
    pub port: u16,
}

const JOB: &str = "/eSCL/ScanJobs/77";

fn input(name: &str) -> String {
    format!(
        "<scan:{name}><scan:MaxWidth>2550</scan:MaxWidth><scan:MaxHeight>3508</scan:MaxHeight>\
         <scan:SettingProfiles><scan:SettingProfile><scan:ColorMode>RGB24</scan:ColorMode>\
         <pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat><scan:DiscreteResolution>\
         <scan:XResolution>300</scan:XResolution><scan:YResolution>300</scan:YResolution>\
         </scan:DiscreteResolution></scan:SettingProfile></scan:SettingProfiles></scan:{name}>"
    )
}

impl Printer {
    pub async fn start(state: State) -> Printer {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let me = Printer {
            state: Arc::new(Mutex::new(state)),
            port: listener.local_addr().expect("an address").port(),
        };
        let p = me.clone();
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                let p = p.clone();
                tokio::spawn(async move { p.serve(s).await });
            }
        });
        me
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn address(&self) -> String {
        format!("http://127.0.0.1:{}/eSCL", self.port)
    }

    /// Whether the last job was taken back; waits a moment for it.
    pub async fn tidied(&self) -> bool {
        for _ in 0..40 {
            if self
                .state()
                .asked
                .iter()
                .any(|a| *a == format!("DELETE {JOB}"))
            {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        false
    }

    async fn serve(&self, mut s: TcpStream) {
        let mut got = Vec::new();
        let mut buf = [0; 4096];
        let (head, rest) = loop {
            match s.read(&mut buf).await {
                Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
                _ => return,
            }
            if let Some(i) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                break (String::from_utf8_lossy(&got[..i]).into_owned(), i + 4);
            }
        };
        let length = head.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())?
        });
        while got.len() < rest + length.unwrap_or(0) {
            match s.read(&mut buf).await {
                Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
                _ => return,
            }
        }
        let line = head.split(' ').take(2).collect::<Vec<_>>().join(" ");
        while line.ends_with("/NextDocument") && self.state().silent {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let body = String::from_utf8_lossy(&got[rest..]).into_owned();
        let answer = self.answer(line, &body);
        let _ = s.write_all(&answer).await;
    }

    fn answer(&self, line: String, body: &str) -> Vec<u8> {
        let mut st = self.state();
        st.asked.push(line.clone());
        let next = format!("GET {JOB}/NextDocument");
        let (status, more, content): (&str, &str, Vec<u8>) = if line == next {
            let first = st.asked.iter().filter(|a| **a == next).count() == 1;
            if st.slow && first {
                ("503 Service Unavailable", "", Vec::new())
            } else if st.breaks > 0 {
                st.breaks -= 1;
                return b"HTTP/1.1 200 OK\r\nContent-Length: 9000\r\n\r\nhalf".to_vec();
            } else if st.left > 0 {
                st.left -= 1;
                ("200 OK", "", st.pages.pop_front().unwrap_or_default())
            } else {
                ("404 Not Found", "", Vec::new())
            }
        } else {
            match line.as_str() {
                "GET /eSCL/ScannerCapabilities" => {
                    let feeder = st.feeder.map(|_| input("AdfSimplexInputCaps"));
                    let xml = format!(
                        "<scan:ScannerCapabilities xmlns:scan=\"s\" xmlns:pwg=\"p\"><pwg:Version>2.0\
                         </pwg:Version><pwg:MakeAndModel>Made-up Jet</pwg:MakeAndModel>{}{}\
                         </scan:ScannerCapabilities>",
                        input("PlatenInputCaps"),
                        feeder.unwrap_or_default()
                    );
                    ("200 OK", "", xml.into_bytes())
                }
                "GET /eSCL/ScannerStatus" => {
                    let feeder = if st.jams && st.pages.is_empty() {
                        Some("ScannerAdfJam")
                    } else {
                        st.feeder
                    };
                    let feeder = feeder.map(|f| format!("<s:AdfState>{f}</s:AdfState>"));
                    let state = if st.strict && st.job {
                        "Processing"
                    } else {
                        "Idle"
                    };
                    let xml = format!(
                        "<s:ScannerStatus xmlns:s='s'><s:State>{state}</s:State>{}</s:ScannerStatus>",
                        feeder.unwrap_or_default()
                    );
                    ("200 OK", "", xml.into_bytes())
                }
                "POST /eSCL/ScanJobs" => {
                    st.job = true;
                    let glass = body.contains(">Platen<");
                    st.left = if glass {
                        1.min(st.pages.len())
                    } else {
                        st.pages.len()
                    };
                    // the job's address names a host nobody else knows
                    let at = "Location: http://printer.invalid/eSCL/ScanJobs/77/\r\n";
                    ("201 Created", at, Vec::new())
                }
                "DELETE /eSCL/ScanJobs/77" => {
                    st.job = false;
                    ("200 OK", "", Vec::new())
                }
                _ => ("404 Not Found", "", b"<html>?</html>".to_vec()),
            }
        };
        let mut all = format!(
            "HTTP/1.1 {status}\r\n{more}Content-Length: {}\r\nConnection: close\r\n\r\n",
            content.len()
        )
        .into_bytes();
        all.extend(content);
        all
    }
}
