//! `lectoscan-service`: Lectoscan without a window. Waits for the Scan button on the scanner and
//! saves every scan with the profile chosen on the panel; see the guide's "Headless" part.

use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand, ValueEnum};
use lectoscan_app::backup::IdentityPlan;
use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::diag::{self, Secret};
use lectoscan_app::i18n;
use lectoscan_app::legacy::{self, FolderMove};
use lectoscan_app::profiles::{Format, Profile, SaveTarget};
use lectoscan_app::secrets::{AUTOMATION, Kind, MemoryStore, SecretStore};
use lectoscan_app::settings::{SaneScanner, Settings};
use lectoscan_automation::{DEFAULT_API_PORT, Hub, api, mqtt};
use lectoscan_net::Endpoint;
use lectoscan_service::after;
use lectoscan_service::client;
use lectoscan_service::config::{self, EnvSecrets, Report};
use lectoscan_service::service::{self, Fallback, Options};
use lectoscan_service::web;
use tokio::sync::watch;

#[cfg(feature = "fake")]
mod fake;

#[derive(Parser)]
#[command(
    name = "lectoscan-service",
    version,
    about = "Lectoscan without a window: waits for the Scan button on the ScanSnap and saves \
             every scan with the profile chosen on its panel"
)]
struct Cli {
    /// Folder with settings.json, identity.json and the log (default: ~/.config/lectoscan); the
    /// service writes into it
    #[arg(long, env = "LECTOSCAN_CONFIG", global = true)]
    config: Option<PathBuf>,
    /// The scanner's IPv4 address (default: search the network, remember the address found)
    #[arg(long, env = "LECTOSCAN_IP", global = true)]
    ip: Option<Ipv4Addr>,
    /// Use this scanner of another maker instead of a ScanSnap: the address of a network scanner
    /// with AirScan, or a name as `lectoscan-service scanners` lists it (Linux: also through SANE);
    /// "off" for a ScanSnap again. Remembered
    #[arg(long, env = "LECTOSCAN_SANE", global = true)]
    sane: Option<String>,
    /// File with Paperless-ngx tokens and PDF passwords, readable by its owner only (default:
    /// secrets.json in the configuration folder, if it is there)
    #[arg(long, env = "LECTOSCAN_SECRETS", global = true)]
    secrets: Option<PathBuf>,
    /// What reads the text on the pages. PaddleOCR is better with tables, receipts and faint
    /// print, Tesseract is quicker and needs less memory (default: as chosen in the web
    /// interface, else auto)
    #[arg(long, env = "LECTOSCAN_OCR", value_enum, global = true)]
    ocr: Option<Ocr>,
    /// Folder with the PaddleOCR models: det.onnx and rec.onnx
    #[arg(
        long,
        env = "LECTOSCAN_OCR_MODELS",
        default_value = "/usr/share/lectoscan/paddle",
        global = true
    )]
    ocr_models: PathBuf,
    /// Offer the scanner on the local network as an AirScan (eSCL) scanner, for iPhone, iPad,
    /// Mac, Linux (SANE airscan) and Windows. No password: anyone on the local network can scan
    /// (default: as chosen in the web interface, else on)
    #[arg(long, env = "LECTOSCAN_ESCL", value_enum, global = true)]
    escl: Option<Switch>,
    /// AirScan port (default: 8080, or a free one when it is taken)
    #[arg(long, env = "LECTOSCAN_ESCL_PORT", global = true)]
    escl_port: Option<u16>,
    /// AirScan only on this address of this machine (default: every address)
    #[arg(long, env = "LECTOSCAN_ESCL_BIND", global = true)]
    escl_bind: Option<IpAddr>,
    /// The scanner's name on phones and computers (default: its model, such as
    /// "ScanSnap iX1600 (Lectoscan)")
    #[arg(long, env = "LECTOSCAN_ESCL_NAME", global = true)]
    escl_name: Option<String>,
    /// Let AirScan clients from outside the local network in (refused by default)
    #[arg(long, env = "LECTOSCAN_ESCL_ANY_SOURCE", global = true)]
    escl_any_source: bool,
    /// The web interface: pair, scan, look at recent scans, change profiles and settings in a
    /// browser on the local network. Its password is chosen at the first opening with a code from
    /// the log
    #[arg(long, env = "LECTOSCAN_WEB", value_enum, default_value_t = Switch::Off, global = true)]
    web: Switch,
    /// The web interface's port
    #[arg(long, env = "LECTOSCAN_WEB_PORT", default_value_t = web::DEFAULT_PORT, global = true)]
    web_port: u16,
    /// The web interface only on this address of this machine (default: every address)
    #[arg(long, env = "LECTOSCAN_WEB_BIND", global = true)]
    web_bind: Option<IpAddr>,
    /// Let browsers from outside the local network in (refused by default; plain HTTP)
    #[arg(long, env = "LECTOSCAN_WEB_ANY_SOURCE", global = true)]
    web_any_source: bool,
    /// The folder the web interface's profiles save into, each in a folder below it (default:
    /// the user's documents folder)
    #[arg(long, env = "LECTOSCAN_SCANS", global = true)]
    scans: Option<PathBuf>,
    /// Start this program or script after each saved document, with the document's files as
    /// arguments (a full path; more in its environment: LECTOSCAN_NAME, LECTOSCAN_PROFILE,
    /// LECTOSCAN_PAGES, LECTOSCAN_TIME)
    #[arg(long, env = "LECTOSCAN_AFTER_SAVE", global = true)]
    after_save: Option<PathBuf>,
    /// The local API for scripts and `lectoscan-service scan` / `status` (bearer token; the token
    /// is made at the first start and kept in the secrets file)
    #[arg(long, env = "LECTOSCAN_API", value_enum, default_value_t = Switch::Off, global = true)]
    api: Switch,
    /// The API's port
    #[arg(long, env = "LECTOSCAN_API_PORT", default_value_t = DEFAULT_API_PORT, global = true)]
    api_port: u16,
    /// The API's address: 127.0.0.1 is this machine only; another address lets scripts on
    /// other machines in (with the token)
    #[arg(
        long,
        env = "LECTOSCAN_API_BIND",
        default_value = "127.0.0.1",
        global = true
    )]
    api_bind: IpAddr,
    /// Publish to this MQTT broker with Home Assistant discovery: mqtt://host:1883, or
    /// mqtts://host:8883 with TLS (default: no MQTT)
    #[arg(long, env = "LECTOSCAN_MQTT", global = true)]
    mqtt: Option<String>,
    /// The user name at the MQTT broker (the password: LECTOSCAN_MQTT_PASSWORD or
    /// "mqtt_password" in the secrets file)
    #[arg(long, env = "LECTOSCAN_MQTT_USER", global = true)]
    mqtt_user: Option<String>,
    /// A certificate authority (PEM file) for mqtts://, besides the system's
    #[arg(long, env = "LECTOSCAN_MQTT_CA", global = true)]
    mqtt_ca: Option<PathBuf>,
    /// Home Assistant's discovery prefix
    #[arg(long, env = "LECTOSCAN_MQTT_DISCOVERY_PREFIX", default_value = mqtt::DEFAULT_DISCOVERY_PREFIX, global = true)]
    mqtt_discovery_prefix: String,
    #[arg(long, default_value_t = 53219, hide = true, global = true)]
    control_port: u16,
    #[arg(long, default_value_t = 53218, hide = true, global = true)]
    scan_port: u16,
    #[arg(long, default_value_t = 52217, hide = true, global = true)]
    discovery_port: u16,
    #[arg(long, default_value_t = 443, hide = true, global = true)]
    https_port: u16,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Switch {
    On,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Ocr {
    /// Linux: PaddleOCR if its models are there and the machine has 2 GB of memory, otherwise
    /// Tesseract. Elsewhere the system's own text recognition
    Auto,
    /// PaddleOCR; the service does not start without its models
    Paddle,
    /// Tesseract (Windows and macOS: the system's own text recognition)
    Tesseract,
}

#[derive(Subcommand)]
enum Command {
    /// Wait for the Scan button and save every scan, until stopped (the default)
    Run,
    /// Add Lectoscan as a user on the scanner; then choose "Lectoscan" on the panel and pair again
    /// to write the profiles there
    Pair,
    /// Take the settings from a backup of the desktop app ("Back up" in its settings)
    Import {
        /// The backup file (.json)
        file: PathBuf,
        /// Take the desktop app's pairing as well: the panel keeps its "Lectoscan" user and
        /// profiles. Then use only one of the two with the scanner.
        #[arg(long)]
        with_identity: bool,
        /// Save every profile's scans into this folder (the desktop's folders are paths of
        /// another computer)
        #[arg(long)]
        folder: Option<PathBuf>,
    },
    /// Check the configuration and list the profiles (does not talk to the scanner)
    Check,
    /// List the scanners of other makers that SANE finds, for `--sane` (Linux)
    Scanners,
    /// Scan with a profile through the running service (its API must be on), as if the Scan
    /// button were pressed with that profile; prints the files saved
    Scan {
        /// The profile's name or id (default: the active profile)
        #[arg(long)]
        profile: Option<String>,
        /// Print the answer as JSON
        #[arg(long)]
        json: bool,
    },
    /// Show the scanner's state from the running service (its API must be on)
    Status {
        /// Print the answer as JSON
        #[arg(long)]
        json: bool,
    },
}

/// Exit code: the configuration is incomplete or wrong (systemd does not restart on it).
const CONFIG_ERROR: u8 = 2;
/// Exit code: pairing or another step failed.
const FAILED: u8 = 1;

fn config_dir(cli: &Cli) -> PathBuf {
    cli.config
        .clone()
        .unwrap_or_else(|| AppDirs::standard().base)
}

/// The scanner's fixed endpoint (`--ip`), or `None` to search.
fn endpoint(cli: &Cli) -> Option<Endpoint> {
    cli.ip.map(|ip| Endpoint {
        ip,
        control_port: cli.control_port,
        scan_port: cli.scan_port,
        discovery_port: cli.discovery_port,
        https_port: cli.https_port,
    })
}

/// A core on `dir` with the secrets in `store`, never the system's credential store.
fn build_core(dir: &Path, ep: Option<Endpoint>, store: Arc<MemoryStore>) -> Core {
    let dirs = AppDirs {
        base: dir.to_path_buf(),
    };
    let core = match ep {
        Some(ep) => Core::with_endpoint(dirs, ep),
        None => Core::new(dirs),
    };
    let core = core
        .with_secret_store(store)
        .with_rescue()
        .with_outbox(true);
    i18n::set_language(core.settings().language.resolve());
    core
}

fn print_report(r: &Report) {
    for w in &r.warnings {
        eprintln!("Warning: {w}");
    }
    for e in &r.errors {
        eprintln!("Error: {e}");
    }
}

/// Reads the secrets file: the one given, else `secrets.json` in `dir` if it is there.
fn read_secrets(cli: &Cli, dir: &Path) -> Result<config::SecretsFile, String> {
    match &cli.secrets {
        Some(path) => config::read_secrets(path, true),
        None => config::read_secrets(&dir.join(config::SECRETS), false),
    }
}

/// Fills `store` for the profiles of `s` and checks them; the secrets are kept out of `core`'s
/// log from now on.
fn secrets_and_check(
    core: &Core,
    file: &config::SecretsFile,
    store: &MemoryStore,
) -> Result<Report, String> {
    let s = core.settings();
    let filled = config::fill_store(&s, file, &EnvSecrets::from_env(), store)?;
    for v in &filled.values {
        core.log().protect(Secret::Id, v);
    }
    use_scanner_password(core, file)?;
    if let Some(t) = file.push_token.as_deref().filter(|t| !t.trim().is_empty()) {
        core.log().protect(Secret::Id, t);
        store.set(Kind::PushToken, AUTOMATION, t)?;
    }
    let mut report = config::check_profiles(&s, store);
    for k in filled.unknown {
        report.warnings.push(format!(
            "the secrets file names \"{k}\", which is no profile"
        ));
    }
    Ok(report)
}

/// Gives `core` the configured Wi-Fi password of an iX500, iX100 or iX110 (needed when it is not
/// the factory one).
fn use_scanner_password(core: &Core, file: &config::SecretsFile) -> Result<(), String> {
    if let Some(pw) = config::scanner_password(file) {
        core.log().protect(Secret::Id, &pw);
        core.set_scanner_password(&pw)?;
    }
    Ok(())
}

/// Least memory for PaddleOCR without being asked for it: a machine sold with 2 GB, of which the
/// system shows a little less. A reading takes up to 700 MB.
const PADDLE_MEMORY: u64 = 1_700_000_000;

/// Switches PaddleOCR on if it is chosen, or by itself where it fits (see [`Ocr`]); returns
/// whether it reads now. An error only if it was chosen and cannot be used.
fn start_paddle(ocr: Ocr, models: &Path, log: &diag::Log) -> Result<bool, String> {
    match ocr {
        Ocr::Tesseract => return Ok(false),
        Ocr::Paddle => lectoscan_doc::paddle::use_models(models)?,
        Ocr::Auto => {
            if !cfg!(target_os = "linux") || !models.is_dir() {
                return Ok(false);
            }
            if let Some(memory) = memory().filter(|m| *m < PADDLE_MEMORY) {
                log.info(format!(
                    "text recognition: Tesseract, because {} MB of memory are too little for \
                     PaddleOCR",
                    memory / 1_000_000
                ));
                return Ok(false);
            }
            if let Err(e) = lectoscan_doc::paddle::use_models(models) {
                log.warn(format!(
                    "text recognition: Tesseract, because PaddleOCR cannot be used: {e}"
                ));
                return Ok(false);
            }
        }
    }
    log.info("text recognition: PaddleOCR");
    Ok(true)
}

/// The memory this service may use, in bytes: the machine's, or the container's limit.
fn memory() -> Option<u64> {
    let read = |path: &str| std::fs::read_to_string(path).ok();
    memory_from(
        &read("/proc/meminfo")?,
        read("/sys/fs/cgroup/memory.max").as_deref(),
    )
}

/// The smaller of `MemTotal` in `/proc/meminfo` and the control group's limit (`max`: none).
fn memory_from(meminfo: &str, limit: Option<&str>) -> Option<u64> {
    let total = meminfo
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))?
        .trim()
        .strip_suffix("kB")?
        .trim()
        .parse::<u64>()
        .ok()?
        * 1024;
    let limit = limit.and_then(|l| l.trim().parse::<u64>().ok());
    Some(limit.map_or(total, |l| l.min(total)))
}

/// Whether the `tesseract` program answers (text recognition and turning pages on Linux).
fn tesseract_found() -> bool {
    std::process::Command::new("tesseract")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// SIGTERM and SIGINT (Ctrl+C) on Unix, Ctrl+C elsewhere.
struct Signals {
    #[cfg(unix)]
    term: tokio::signal::unix::Signal,
    #[cfg(unix)]
    int: tokio::signal::unix::Signal,
}

impl Signals {
    fn new() -> std::io::Result<Signals> {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            Ok(Signals {
                term: signal(SignalKind::terminate())?,
                int: signal(SignalKind::interrupt())?,
            })
        }
        #[cfg(not(unix))]
        Ok(Signals {})
    }

    async fn next(&mut self) {
        #[cfg(unix)]
        tokio::select! {
            _ = self.term.recv() => {}
            _ = self.int.recv() => {}
        }
        #[cfg(not(unix))]
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// The scanner to talk to: the built-in test scanner when it is on, else `--ip` or a search.
async fn scanner(cli: &Cli, dir: &Path) -> Option<Endpoint> {
    #[cfg(feature = "fake")]
    if let Some(ep) = fake::start(dir).await {
        return Some(ep);
    }
    let _ = dir;
    endpoint(cli)
}

/// The name on phones and computers: the one given, else the scanner's model. A scanner that never
/// answered yet gets its model at the next start.
fn escl_name(cli: &Cli, model: Option<&str>) -> String {
    match (cli.escl_name.as_deref().map(str::trim), model) {
        (Some(name), _) if !name.is_empty() => name.to_owned(),
        (_, Some(model)) => format!("{model} (Lectoscan)"),
        (_, None) => lectoscan_escl::DEFAULT_NAME.to_owned(),
    }
}

fn escl_config(cli: &Cli, core: &Core) -> lectoscan_escl::Config {
    lectoscan_escl::Config {
        bind: cli.escl_bind,
        port: cli.escl_port,
        name: escl_name(cli, core.model().map(|m| m.name)),
        any_source: cli.escl_any_source,
        announce: true,
    }
}

/// One line about the AirScan (eSCL) server for `check`.
fn describe_escl(cli: &Cli, dir: &Path, core: &Core) -> String {
    if !Chosen::load(dir).airscan(cli) {
        return "off".to_owned();
    }
    let port = match cli.escl_port {
        Some(p) => p.to_string(),
        None => format!("{} (or a free one)", lectoscan_escl::DEFAULT_PORT),
    };
    let on = match cli.escl_bind {
        Some(ip) => format!("address {ip}"),
        None => "every address".to_owned(),
    };
    let from = if cli.escl_any_source {
        "clients from anywhere"
    } else {
        "local network only"
    };
    let name = escl_name(cli, core.model().map(|m| m.name));
    format!("on as \"{name}\", port {port}, {on}, {from}")
}

/// What was switched in the web interface (`service.json`); options and the environment win.
#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Chosen {
    ocr: Option<Ocr>,
    airscan: Option<bool>,
}

impl Chosen {
    fn load(dir: &Path) -> Chosen {
        std::fs::read_to_string(dir.join(CHOSEN))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn save(&self, dir: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(CHOSEN), text).map_err(|e| e.to_string())
    }

    fn ocr(&self, cli: &Cli) -> Ocr {
        cli.ocr.or(self.ocr).unwrap_or(Ocr::Auto)
    }

    fn airscan(&self, cli: &Cli) -> bool {
        cli.escl
            .map(|s| s == Switch::On)
            .or(self.airscan)
            .unwrap_or(true)
    }
}

/// The file of [`Chosen`] in the configuration folder.
const CHOSEN: &str = "service.json";

/// The parts the web interface switches while the service runs.
struct Parts {
    cli: Arc<Cli>,
    dir: PathBuf,
    core: Arc<Core>,
    chosen: std::sync::Mutex<Chosen>,
    escl: tokio::sync::Mutex<Option<lectoscan_escl::Running>>,
}

impl Parts {
    fn chosen(&self) -> std::sync::MutexGuard<'_, Chosen> {
        self.chosen.lock().unwrap_or_else(|p| p.into_inner())
    }

    async fn stop(&self) {
        if let Some(e) = self.escl.lock().await.take() {
            e.stop().await;
        }
    }

    async fn switch_to(&self, ocr: Ocr, airscan: bool) -> Result<(), String> {
        // held to the end: two browsers never start the server twice
        let mut escl = self.escl.lock().await;
        let now = *self.chosen();
        let mut new = now;
        if self.cli.ocr.is_none() && ocr != now.ocr(&self.cli) {
            let (models, core) = (self.cli.ocr_models.clone(), self.core.clone());
            let paddle =
                tokio::task::spawn_blocking(move || start_paddle(ocr, &models, core.log()))
                    .await
                    .map_err(|e| e.to_string())??;
            if !paddle {
                lectoscan_doc::paddle::stop();
            }
            new.ocr = Some(ocr);
        }
        if self.cli.escl.is_none() && airscan != now.airscan(&self.cli) {
            if airscan {
                *escl = start_escl(&self.cli, &self.dir, &self.core).await;
            } else if let Some(e) = escl.take() {
                e.stop().await;
                self.core.log().info("AirScan (eSCL): off");
            }
            new.airscan = Some(airscan);
        }
        *self.chosen() = new;
        new.save(&self.dir)
    }
}

impl web::Host for Parts {
    fn switches(&self) -> web::Switches {
        let c = *self.chosen();
        web::Switches {
            ocr: c
                .ocr(&self.cli)
                .to_possible_value()
                .map(|v| v.get_name().to_owned())
                .unwrap_or_default(),
            ocr_fixed: self.cli.ocr.is_some(),
            airscan: c.airscan(&self.cli),
            airscan_fixed: self.cli.escl.is_some(),
        }
    }

    fn switch<'a>(&'a self, ocr: &'a str, airscan: bool) -> web::SwitchFuture<'a> {
        Box::pin(async move { self.switch_to(Ocr::from_str(ocr, true)?, airscan).await })
    }
}

/// The folder the web interface's profiles save into.
fn scans_folder(cli: &Cli) -> PathBuf {
    cli.scans
        .clone()
        .unwrap_or_else(|| Settings::default().folder)
}

/// Starts the web interface when it is on. A failure is only logged: the Scan button works
/// without it.
async fn start_web(
    cli: &Cli,
    dir: &Path,
    hub: &Arc<Hub>,
    parts: &Arc<Parts>,
) -> Option<web::Running> {
    if cli.web == Switch::Off {
        return None;
    }
    let cfg = web::Config {
        bind: cli.web_bind,
        port: cli.web_port,
        any_source: cli.web_any_source,
        scans: scans_folder(cli),
        secrets: secrets_path(cli, dir),
        ip_fixed: cli.ip.is_some(),
        review_wait: web::REVIEW_WAIT,
    };
    let log = hub.core().log();
    match web::start(hub.clone(), parts.clone(), dir, cfg).await {
        Ok(r) => {
            log.info(format!(
                "web interface: open http://<address of this machine>:{} in a browser{}",
                r.port,
                if cli.web_any_source {
                    "; browsers from outside the local network allowed"
                } else {
                    ""
                }
            ));
            // only for the terminal, the journal or `docker logs`, not for the log file
            if let Some(code) = r.code() {
                println!("The code for choosing the web interface's password: {code}");
            }
            Some(r)
        }
        Err(e) => {
            log.error(format!("web interface: not started: {e}"));
            None
        }
    }
}

/// Starts the AirScan (eSCL) server. A failure is only logged: the Scan button works without it.
async fn start_escl(cli: &Cli, dir: &Path, core: &Arc<Core>) -> Option<lectoscan_escl::Running> {
    match lectoscan_escl::start(core.clone(), dir, &escl_config(cli, core)).await {
        Ok(r) => {
            core.log().info(format!(
                "AirScan (eSCL): the scanner is offered on the local network, port {}{}{}",
                r.port,
                if r.announced {
                    ""
                } else {
                    ", not announced (add it by address)"
                },
                if cli.escl_any_source {
                    ", clients from outside the local network allowed"
                } else {
                    ""
                }
            ));
            Some(r)
        }
        Err(e) => {
            core.log().warn(format!("AirScan (eSCL): not offered: {e}"));
            None
        }
    }
}

/// The secrets file the service reads and writes: the one given, else `secrets.json` in `dir`.
fn secrets_path(cli: &Cli, dir: &Path) -> PathBuf {
    cli.secrets
        .clone()
        .unwrap_or_else(|| dir.join(config::SECRETS))
}

/// The API token: given in the environment or the secrets file, else made now and stored in the
/// secrets file.
fn api_token(cli: &Cli, dir: &Path, file: &config::SecretsFile) -> Result<String, String> {
    if let Some(t) = config::api_token(file)? {
        return Ok(t);
    }
    let token = lectoscan_automation::new_token()?;
    let path = secrets_path(cli, dir);
    config::store_api_token(&path, &token)?;
    eprintln!(
        "A new API token is stored as \"api_token\" in {}; scripts send it as \
         \"Authorization: Bearer <token>\".",
        path.display()
    );
    Ok(token)
}

/// The MQTT setup, when a broker is given.
fn mqtt_config(
    cli: &Cli,
    dir: &Path,
    file: &config::SecretsFile,
) -> Result<Option<mqtt::Config>, String> {
    let Some(url) = cli.mqtt.as_deref().filter(|u| !u.trim().is_empty()) else {
        return Ok(None);
    };
    mqtt::parse_url(url).map_err(|e| format!("MQTT broker: {e}"))?;
    if let Some(ca) = &cli.mqtt_ca
        && !ca.is_file()
    {
        return Err(format!(
            "MQTT: the certificate file {} is not there",
            ca.display()
        ));
    }
    Ok(Some(mqtt::Config {
        url: url.to_owned(),
        user: cli.mqtt_user.clone().filter(|u| !u.is_empty()),
        password: config::mqtt_password(file),
        ca: cli.mqtt_ca.clone(),
        discovery_prefix: cli.mqtt_discovery_prefix.clone(),
        uuid: lectoscan_automation::installation_uuid(dir)?,
    }))
}

/// Starts the API when it is on. A failure is only logged: the Scan button works without it.
async fn start_api(cli: &Cli, hub: &Arc<Hub>, token: Option<String>) -> Option<api::Running> {
    let token = token?;
    let cfg = api::Config {
        bind: cli.api_bind,
        port: cli.api_port,
        token,
    };
    match api::start(hub.clone(), &cfg).await {
        Ok(r) => {
            hub.core().log().info(format!(
                "API: scripts reach Lectoscan at port {}{}",
                r.addr.port(),
                if cli.api_bind.is_loopback() {
                    " of this machine only"
                } else {
                    ", also from other machines (with the token)"
                }
            ));
            Some(r)
        }
        Err(e) => {
            hub.core().log().error(format!("API: not started: {e}"));
            None
        }
    }
}

async fn run(cli: &Arc<Cli>, dir: &Path) -> u8 {
    let web = cli.web == Switch::On;
    // with the web interface a new service starts empty: everything else happens in the browser
    let first = web && !dir.join(config::SETTINGS).exists();
    if first && let Err(e) = first_start(cli, dir) {
        eprintln!("Error: {e}");
        return CONFIG_ERROR;
    }
    let paired = match config::check_settings_file(dir)
        .and_then(|()| config::paired(dir, usb(cli) || web || through_sane(cli, dir)))
    {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Error: {e}");
            return CONFIG_ERROR;
        }
    };
    let file = match read_secrets(cli, dir) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("Error: {e}");
            return CONFIG_ERROR;
        }
    };
    let store = config::new_store();
    let ep = scanner(cli, dir).await;
    let fixed = ep.is_some();
    let mut core = build_core(dir, ep, store.clone());
    if cli.api != Switch::On && cli.mqtt.as_deref().is_none_or(|u| u.trim().is_empty()) {
        // scripts and Home Assistant want to know at once whether paper is in
        core = core.with_rest();
    }
    let core = Arc::new(core);
    // the same redacted lines as logs/lectoscan.log, for the journal or `docker logs`
    let journal = std::env::var_os("JOURNAL_STREAM").is_some();
    core.log().mirror(Box::new(std::io::stdout()), journal);
    diag::install_panic_hook(core.log().clone());
    let mut report = match secrets_and_check(&core, &file, &store) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Error: {e}");
            return CONFIG_ERROR;
        }
    };
    if first {
        // of course the folders are not there yet
        report.warnings.clear();
    }
    print_report(&report);
    if !report.errors.is_empty() {
        eprintln!("The service does not start until the errors above are fixed.");
        return CONFIG_ERROR;
    }
    let token = if cli.api == Switch::On {
        match api_token(cli, dir, &file) {
            Ok(t) => Some(t),
            Err(e) => {
                eprintln!("Error: {e}");
                return CONFIG_ERROR;
            }
        }
    } else {
        None
    };
    let chosen = Chosen::load(dir);
    let paddle = match start_paddle(chosen.ocr(cli), &cli.ocr_models, core.log()) {
        Ok(on) => on,
        Err(e) => {
            eprintln!("Error: text recognition with PaddleOCR: {e}");
            return CONFIG_ERROR;
        }
    };
    let mqtt_cfg = match mqtt_config(cli, dir, &file) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error: {e}");
            return CONFIG_ERROR;
        }
    };
    if let Some(Err(e)) = cli.after_save.as_deref().map(after::check) {
        eprintln!("Error: {e}");
        return CONFIG_ERROR;
    }
    if let Err(e) = take_sane(cli, &core).await {
        eprintln!("Error: {e}");
        return CONFIG_ERROR;
    }
    let s = core.settings();
    let on = |b: bool| if b { "on" } else { "off" };
    core.log().info(format!(
        "service {} started: {} profiles, profiles on the panel {}, scanner {}, fallback folder \"{}\"",
        env!("CARGO_PKG_VERSION"),
        s.profiles.len(),
        on(s.panel_profiles),
        if core.sane().is_some() {
            "of another maker"
        } else if fixed {
            "at a fixed address"
        } else if !paired && web {
            "not paired yet (open the web interface)"
        } else if !paired {
            "on USB only (not paired: to scan over Wi-Fi run `lectoscan-service pair`)"
        } else if lectoscan_app::usb::SUPPORTED {
            "on USB or searched on the network"
        } else {
            "searched on the network"
        },
        diag::folder_name(&config::fallback_folder(dir)),
    ));
    lectoscan_app::core::warm_up_text_recognition(core.log().clone());
    // Windows and macOS read with their own text recognition; elsewhere Tesseract is needed
    if cfg!(not(any(windows, target_os = "macos")))
        && s.profiles.iter().any(|p| p.ocr || p.auto_rotate)
        && !tesseract_found()
    {
        core.log().warn(if paddle {
            "text recognition: the tesseract program is not installed; pages are not turned \
                 upright until it is (no restart needed: the next scan looks for it again)"
        } else {
            "text recognition: the tesseract program is not installed; PDFs get no text layer \
                 and pages are not turned upright until it is (no restart needed: the next scan \
                 looks for it again)"
        });
    }
    let mut signals = match Signals::new() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Error: cannot watch for stop signals: {e}");
            return FAILED;
        }
    };
    let hub = Hub::new(
        core.clone(),
        Arc::new(Fallback {
            folder: config::fallback_folder(dir),
        }),
    );
    hub.follow_history();
    tokio::spawn(lectoscan_automation::push::follow(hub.clone()));
    let escl = if chosen.airscan(cli) {
        start_escl(cli, dir, &core).await
    } else {
        core.log().info("AirScan (eSCL): off");
        None
    };
    let parts = Arc::new(Parts {
        cli: cli.clone(),
        dir: dir.to_path_buf(),
        core: core.clone(),
        chosen: std::sync::Mutex::new(chosen),
        escl: tokio::sync::Mutex::new(escl),
    });
    let web = start_web(cli, dir, &hub, &parts).await;
    let api = start_api(cli, &hub, token).await;
    let mqtt = match mqtt_cfg.map(|c| mqtt::start(hub.clone(), &c)).transpose() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("Error: MQTT: {e}");
            return CONFIG_ERROR;
        }
    };
    let after = cli
        .after_save
        .clone()
        .map(|p| after::start(&hub, p, after::LIMIT));
    let (tx, rx) = watch::channel(false);
    let opts = Options::default();
    let mut svc = {
        let hub = hub.clone();
        tokio::spawn(async move { service::run(&hub, rx, &opts).await })
    };
    let stop_servers = async |web: Option<web::Running>, api: Option<api::Running>| {
        if let Some(w) = web {
            w.stop().await;
        }
        parts.stop().await;
        if let Some(a) = api {
            a.stop().await;
        }
    };
    tokio::select! {
        r = &mut svc => {
            core.log().error(format!("service: the loop ended by itself: {r:?}"));
            stop_servers(web, api).await;
            if let Some(m) = mqtt {
                m.stop().await;
            }
            return FAILED;
        }
        () = signals.next() => {}
    }
    core.log()
        .info("service: stop signal; a running scan is finished and saved first");
    stop_servers(web, api).await;
    let _ = tx.send(true);
    let code = tokio::select! {
        r = &mut svc => match r {
            Ok(()) => {
                core.log().info("service: stopped");
                0
            }
            Err(e) => {
                core.log().error(format!("service: the loop failed: {e}"));
                FAILED
            }
        },
        () = signals.next() => {
            core.log().warn("service: second stop signal, ending at once");
            FAILED
        }
    };
    if code == 0
        && let Some(a) = after
    {
        tokio::select! {
            () = a.stop() => {}
            () = signals.next() => core.log().warn("service: second stop signal, ending at once"),
        }
    }
    // last: Home Assistant hears of the last scan, then "offline"
    if let Some(m) = mqtt {
        m.stop().await;
    }
    code
}

/// Writes the settings of a new service (see [`config::first_settings`]).
fn first_start(cli: &Cli, dir: &Path) -> Result<(), String> {
    let scans = scans_folder(cli);
    if !scans.is_absolute() {
        return Err("--scans needs a full path, such as /srv/scans".to_owned());
    }
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("the folder {} cannot be made: {e}", dir.display()))?;
    config::first_settings(&scans, i18n::detect())
        .save(dir)
        .map_err(|e| {
            format!(
                "{SETTINGS} cannot be written: {e}",
                SETTINGS = config::SETTINGS
            )
        })
}

/// Whether a scanner on USB may be used: not when one is given by its address.
fn usb(cli: &Cli) -> bool {
    lectoscan_app::usb::SUPPORTED && cli.ip.is_none()
}

/// Awaits `fut` to the end: a stop signal must not cut a write to the scanner's user list short,
/// the scanner would stay on "Wird verarbeitet".
async fn to_the_end<T>(fut: impl std::future::Future<Output = T>) -> T {
    tokio::pin!(fut);
    let Ok(mut signals) = Signals::new() else {
        return fut.await;
    };
    loop {
        tokio::select! {
            r = &mut fut => break r,
            () = signals.next() => {
                eprintln!("Please wait: pairing is being finished cleanly ...");
            }
        }
    }
}

async fn pair(cli: &Cli, dir: &Path) -> u8 {
    // the panel gets the profiles of the settings: they come first
    if let Err(e) = config::check_settings_file(dir) {
        eprintln!("Error: {e}");
        return CONFIG_ERROR;
    }
    let file = match read_secrets(cli, dir) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("Error: {e}");
            return CONFIG_ERROR;
        }
    };
    let core = build_core(dir, scanner(cli, dir).await, config::new_store());
    if let Err(e) = use_scanner_password(&core, &file) {
        eprintln!("Error: {e}");
        return CONFIG_ERROR;
    }
    if core.pairing_needs_panel().await {
        println!(
            "Confirm on the scanner's touch panel that this computer may connect (up to 2 minutes) ..."
        );
    }
    match to_the_end(core.pair()).await {
        Ok(o) if o.profile_written => {
            println!("Paired, and the profiles are on the scanner's panel. Start the service now.");
            0
        }
        Ok(_) => {
            println!(
                "Paired. On the scanner's touch panel tap the user name at the top, choose \
                 \"Lectoscan\", then run `lectoscan-service pair` again to put the profiles there."
            );
            0
        }
        Err(e) => {
            eprintln!("Error: {e}");
            FAILED
        }
    }
}

/// One line about a profile for `import` and `check`.
fn describe(p: &Profile) -> String {
    let format = match p.format {
        Format::Pdf => "PDF",
        Format::Jpeg => "JPEG",
    };
    let mut to: Vec<String> = Vec::new();
    if !config::keeps_only_failures(p) {
        to.push(p.folder.display().to_string());
    }
    // the profile's other folders
    to.extend(
        p.target_folders()
            .into_iter()
            .filter(|f| *f != p.folder)
            .map(|f| f.display().to_string()),
    );
    if p.sends_to_paperless() {
        to.push("Paperless-ngx".to_owned());
    }
    if p.sends_to_webdav() {
        to.push("WebDAV".to_owned());
    }
    if p.sends_to_s3() {
        to.push("S3".to_owned());
    }
    let asks = if p.ask_targets && !p.automatic {
        " (asks where to save in the desktop app; here without asking)"
    } else {
        ""
    };
    format!(
        "{}: {} dpi, {format}, to {}{asks}",
        p.name,
        p.dpi,
        to.join(" and ")
    )
}

fn import(dir: &Path, file: &Path, with_identity: bool, folder: Option<&Path>) -> u8 {
    if let Some(f) = folder
        && !f.is_absolute()
    {
        eprintln!("Error: --folder needs a full path, such as /srv/scans");
        return CONFIG_ERROR;
    }
    let core = build_core(dir, None, config::new_store());
    let info = match core.read_backup(file) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("Error: {e}");
            return CONFIG_ERROR;
        }
    };
    let Some(mut s) = info.settings else {
        eprintln!("Error: {} holds no settings", file.display());
        return CONFIG_ERROR;
    };
    if with_identity {
        match core.import_backup(file, true) {
            Ok(o) => {
                match o.identity {
                    IdentityPlan::Take => println!(
                        "Pairing taken over: the panel keeps its \"Lectoscan\" user and profiles. \
                         Use only the service or the desktop app with the scanner, not both."
                    ),
                    IdentityPlan::Same => println!("The pairing is the same as before."),
                    IdentityPlan::Kept => println!(
                        "Note: this folder has a pairing of its own already; it stays (the \
                         backup's was not taken)."
                    ),
                    // only the app offers to replace a pairing
                    IdentityPlan::Replaced => println!("The pairing was replaced."),
                    IdentityPlan::None => {
                        println!("Note: the backup holds no pairing; run `lectoscan-service pair`.")
                    }
                }
                s = core.settings();
            }
            Err(e) => {
                eprintln!("Error: {e}");
                return CONFIG_ERROR;
            }
        }
    }
    if let Some(f) = folder {
        s.folder = f.to_path_buf();
        for p in &mut s.profiles {
            // one folder instead of the desktop's folders; Paperless-ngx, WebDAV and S3 stay
            let folders = !p.target_folders().is_empty();
            p.targets.retain(|t| t.path().is_none());
            if folders {
                p.targets.insert(0, SaveTarget::folder(f));
            }
            p.last_targets.clear();
            p.folder = f.to_path_buf();
            p.fix_targets();
        }
    }
    // the desktop's recently used and further folders mean nothing here
    s.recent_folders.clear();
    s.favorite_folders.clear();
    if let Err(e) = core.set_settings(s) {
        eprintln!("Error: {e}");
        return CONFIG_ERROR;
    }
    println!(
        "Settings taken over into {}:",
        dir.join(config::SETTINGS).display()
    );
    for p in &core.settings().profiles {
        println!("  {}", describe(p));
    }
    println!("Next: `lectoscan-service check`.");
    0
}

/// The scanners for `--sane`, one a line: the name, then maker and model.
async fn scanners() -> u8 {
    match lectoscan_app::core::sane_scanners().await {
        Ok(found) if found.is_empty() => {
            println!("{}", i18n::t("sane.none"));
            FAILED
        }
        Ok(found) => {
            for s in found {
                println!("{}\t{}", s.name, s.label);
            }
            0
        }
        Err(e) => {
            eprintln!("Error: {e}");
            FAILED
        }
    }
}

/// Whether the settings in `dir` or the command line name a scanner for SANE.
fn through_sane(cli: &Cli, dir: &Path) -> bool {
    let network = |s: &SaneScanner| s.network().is_some();
    match cli.sane.as_deref() {
        Some("" | "off") => false,
        Some(name) => {
            lectoscan_app::sane::SUPPORTED
                || lectoscan_app::core::is_scanner_address(name)
                || network(&SaneScanner {
                    name: name.to_owned(),
                    label: String::new(),
                })
        }
        None => Settings::load(dir)
            .sane
            .is_some_and(|s| lectoscan_app::sane::SUPPORTED || network(&s)),
    }
}

/// Remembers what `--sane` says. The label is the one the scanner has in SANE's list, if it is
/// on now, else its name.
async fn take_sane(cli: &Cli, core: &Core) -> Result<(), String> {
    let Some(name) = cli.sane.as_deref() else {
        return Ok(());
    };
    if matches!(name, "" | "off") {
        return core.choose_sane(None).await;
    }
    let now = core.settings().sane;
    if now.as_ref().is_some_and(|s| s.name == name) {
        return Ok(());
    }
    if lectoscan_app::core::is_scanner_address(name) {
        let host = |a: &str| {
            let a = a.split("://").last().unwrap_or(a);
            a.split(['/', ':']).next().unwrap_or(a).to_owned()
        };
        // chosen before at this address: it may be off now
        if now.is_some_and(|s| s.network().is_some_and(|(a, _)| host(a) == host(name))) {
            return Ok(());
        }
        let s = lectoscan_app::core::network_scanner_at(name).await?;
        return core.choose_sane(Some(s)).await;
    }
    let listed = lectoscan_app::core::sane_scanners().await?;
    let scanner = listed
        .into_iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| SaneScanner {
            name: name.to_owned(),
            label: name.to_owned(),
        });
    core.choose_sane(Some(scanner)).await
}

fn check(cli: &Cli, dir: &Path) -> u8 {
    println!("Configuration folder: {}", dir.display());
    let web = cli.web == Switch::On;
    if web && !dir.join(config::SETTINGS).exists() {
        println!(
            "New: settings are made at the first start. Then open port {} of this machine in a \
             browser and set it up there.",
            cli.web_port
        );
        return 0;
    }
    if let Err(e) = config::check_settings_file(dir) {
        eprintln!("Error: {e}");
        return CONFIG_ERROR;
    }
    let mut report = Report::default();
    let paired = config::paired(dir, usb(cli) || through_sane(cli, dir));
    match &paired {
        Err(_) if web && !dir.join(config::IDENTITY).exists() => report
            .warnings
            .push("not paired yet: do it in the web interface".to_owned()),
        Err(e) => report.errors.push(e.clone()),
        Ok(_) => {}
    }
    let file = match read_secrets(cli, dir) {
        Ok(f) => f,
        Err(e) => {
            report.errors.push(e);
            config::SecretsFile::default()
        }
    };
    let store = config::new_store();
    let core = build_core(dir, endpoint(cli), store.clone());
    match secrets_and_check(&core, &file, &store) {
        Ok(r) => {
            report.errors.extend(r.errors);
            report.warnings.extend(r.warnings);
        }
        Err(e) => report.errors.push(e),
    }
    let s: Settings = core.settings();
    println!(
        "Paired: {}",
        match paired {
            Ok(true) => "yes",
            Ok(false) => "no (not needed over USB or for another maker's scanner)",
            Err(_) => "no",
        }
    );
    match cli.ip {
        _ if through_sane(cli, dir) => println!("Scanner: of another maker"),
        Some(ip) => println!("Scanner: {ip}"),
        None if core.usb_present() => println!("Scanner: on USB"),
        None if paired == Ok(false) => println!("Scanner: on USB, none plugged in now"),
        None => println!("Scanner: searched on the network"),
    }
    println!(
        "Profiles ({}; {}):",
        s.profiles.len(),
        if s.panel_profiles {
            "all on the panel, the Scan button uses the one chosen there"
        } else {
            "the panel shows \"Lectoscan\", the Scan button uses the active profile"
        }
    );
    for p in &s.profiles {
        let active = if p.id == s.profile { " (active)" } else { "" };
        println!("  {}{active}", describe(p));
    }
    println!(
        "Scans that cannot be saved go into: {}",
        config::fallback_folder(dir).display()
    );
    println!("AirScan (eSCL): {}", describe_escl(cli, dir, &core));
    if cli.api == Switch::On {
        let token = match config::api_token(&file) {
            Ok(Some(_)) => "token set",
            Ok(None) => "a token is made at the first start",
            Err(e) => {
                report.errors.push(e);
                "token unusable"
            }
        };
        println!(
            "API: on, {}, {token}",
            std::net::SocketAddr::new(cli.api_bind, cli.api_port)
        );
    } else {
        println!("API: off");
    }
    if web {
        println!("Web interface: on, port {}", cli.web_port);
    } else {
        println!("Web interface: off");
    }
    match mqtt_config(cli, dir, &file) {
        Ok(Some(c)) => println!(
            "MQTT: {}{}, Home Assistant discovery under \"{}\"",
            c.url,
            c.user
                .as_deref()
                .map(|u| format!(" as \"{u}\""))
                .unwrap_or_default(),
            c.discovery_prefix
        ),
        Ok(None) => println!("MQTT: off"),
        Err(e) => {
            println!("MQTT: not usable");
            report.errors.push(e);
        }
    }
    print_report(&report);
    if report.errors.is_empty() {
        println!("OK");
        0
    } else {
        CONFIG_ERROR
    }
}

/// The token for `scan` and `status`: as the service reads it.
fn client_token(cli: &Cli, dir: &Path) -> Result<String, String> {
    let file = read_secrets(cli, dir)?;
    config::api_token(&file)?.ok_or_else(|| {
        format!(
            "no API token: start the service with LECTOSCAN_API=on once (it stores one in {}), \
             or set {}",
            secrets_path(cli, dir).display(),
            config::ENV_API_TOKEN
        )
    })
}

/// `scan` and `status`: ask the running service.
async fn ask(cli: &Cli, dir: &Path, scan: Option<Option<&str>>, json: bool) -> u8 {
    let token = match client_token(cli, dir) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("Error: {e}");
            return CONFIG_ERROR;
        }
    };
    let addr = client::api_addr(cli.api_bind, cli.api_port);
    let r = match scan {
        Some(profile) => {
            let body = serde_json::json!({ "profile": profile.unwrap_or("") }).to_string();
            client::request(
                addr,
                &token,
                "POST",
                "/api/v1/scan",
                Some(&body),
                client::SCAN_WAIT,
            )
            .await
        }
        None => {
            client::request(
                addr,
                &token,
                "GET",
                "/api/v1/status",
                None,
                client::STATUS_WAIT,
            )
            .await
        }
    };
    let r = match r {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Error: {e}");
            return FAILED;
        }
    };
    if r.status == 401 {
        eprintln!("Error: the service refused the API token; is it the one in its secrets file?");
        return CONFIG_ERROR;
    }
    if json {
        println!("{}", r.body);
    } else if r.status == 200 {
        println!(
            "{}",
            if scan.is_some() {
                client::describe_scan(&r.body)
            } else {
                client::describe_status(&r.body)
            }
        );
    } else if r.body["documents"].is_array() {
        eprintln!("{}", client::describe_scan(&r.body));
    } else {
        eprintln!(
            "Error: {}",
            r.body["error"].as_str().unwrap_or("the service refused")
        );
    }
    if r.status == 200 { 0 } else { FAILED }
}

/// Takes over the folder of the app's old name next to `dir` (`/var/lib/onyxscan` for
/// `/var/lib/lectoscan`, `~/.config/onyxscan` for `~/.config/lectoscan`) when `dir` is missing or
/// empty: copies it, the old one stays as it was. Only for a folder named after the app (a
/// container's `/config` stays as it is).
fn adopt_old_config(dir: &Path) {
    let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    if !name.contains("lectoscan") {
        return;
    }
    let old = dir.with_file_name(name.replace("lectoscan", "onyxscan"));
    match legacy::adopt_old_folder(&old, dir) {
        FolderMove::Copied { from } => eprintln!(
            "Note: copied the folder of the old name {} to {} (the old one stays as it was)",
            from.display(),
            dir.display()
        ),
        FolderMove::Failed(e) => eprintln!(
            "Warning: the folder of the old name is not taken over: {e}. As root:              cp -a {old}/. {dir}/ && chown -R lectoscan:lectoscan {dir}",
            old = old.display(),
            dir = dir.display()
        ),
        FolderMove::Nothing => {}
    }
}

fn main() -> ExitCode {
    if lectoscan_app::sane::start() {
        // this run was the helper for SANE
        return ExitCode::SUCCESS;
    }
    // SAFETY: first thing in main, before the async runtime or any other thread is started.
    let adopted = unsafe { legacy::adopt_old_env() };
    for name in adopted {
        let old = name.replacen(legacy::ENV_PREFIX, legacy::OLD_ENV_PREFIX, 1);
        eprintln!("Note: {old} is the old name of {name}; it is read as {name}");
    }
    match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt.block_on(serve()),
        Err(e) => {
            eprintln!("Error: cannot start: {e}");
            ExitCode::from(FAILED)
        }
    }
}

async fn serve() -> ExitCode {
    let cli = Arc::new(Cli::parse());
    let dir = config_dir(&cli);
    if !matches!(cli.command, Some(Command::Import { .. })) {
        adopt_old_config(&dir);
    }
    let code = match &cli.command {
        None | Some(Command::Run) => run(&cli, &dir).await,
        Some(Command::Pair) => pair(&cli, &dir).await,
        Some(Command::Import {
            file,
            with_identity,
            folder,
        }) => import(&dir, file, *with_identity, folder.as_deref()),
        Some(Command::Check) => check(&cli, &dir),
        Some(Command::Scanners) => scanners().await,
        Some(Command::Scan { profile, json }) => {
            ask(&cli, &dir, Some(profile.as_deref()), *json).await
        }
        Some(Command::Status { json }) => ask(&cli, &dir, None, *json).await,
    };
    ExitCode::from(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_is_the_machines_or_the_containers_limit() {
        // a Raspberry Pi with 2 GB
        let info = "MemTotal:        1893304 kB\nMemFree:          123456 kB\n";
        assert_eq!(memory_from(info, None), Some(1_938_743_296));
        assert_eq!(memory_from(info, Some("max\n")), Some(1_938_743_296));
        assert_eq!(memory_from(info, Some("536870912\n")), Some(536_870_912));
        assert_eq!(memory_from("nothing", Some("536870912")), None);
        assert!(memory_from(info, None).unwrap() >= PADDLE_MEMORY);
    }

    #[test]
    fn the_network_scanner_is_named_after_its_model() {
        let cli =
            |args: &[&str]| Cli::try_parse_from([&["lectoscan-service"], args].concat()).unwrap();
        let (plain, named) = (cli(&[]), cli(&["--escl-name", "Office"]));
        let model = Some("ScanSnap iX1500");
        assert_eq!(escl_name(&plain, model), "ScanSnap iX1500 (Lectoscan)");
        assert_eq!(escl_name(&plain, None), "ScanSnap (Lectoscan)");
        assert_eq!(escl_name(&named, model), "Office");
        assert_eq!(
            escl_name(&cli(&["--escl-name", " "]), model),
            "ScanSnap iX1500 (Lectoscan)"
        );
    }

    #[test]
    fn options_win_over_what_was_switched_in_the_browser() {
        let cli =
            |args: &[&str]| Cli::try_parse_from([&["lectoscan-service"], args].concat()).unwrap();
        let none = Chosen::default();
        let chosen = Chosen {
            ocr: Some(Ocr::Tesseract),
            airscan: Some(false),
        };
        let (plain, given) = (cli(&[]), cli(&["--escl", "on", "--ocr", "auto"]));
        assert!(none.airscan(&plain) && none.ocr(&plain) == Ocr::Auto);
        assert!(!chosen.airscan(&plain) && chosen.ocr(&plain) == Ocr::Tesseract);
        assert!(chosen.airscan(&given) && chosen.ocr(&given) == Ocr::Auto);
    }

    #[test]
    fn what_reads_the_text_can_be_chosen() {
        let ocr = |args: &[&str]| {
            Cli::try_parse_from([&["lectoscan-service"], args].concat()).map(|c| c.ocr)
        };
        assert!(ocr(&[]).is_ok_and(|o| o.is_none()));
        assert!(ocr(&["--ocr", "auto"]).is_ok_and(|o| o == Some(Ocr::Auto)));
        assert!(ocr(&["--ocr", "paddle"]).is_ok_and(|o| o == Some(Ocr::Paddle)));
        assert!(ocr(&["--ocr", "tesseract"]).is_ok_and(|o| o == Some(Ocr::Tesseract)));
        assert!(ocr(&["--ocr", "other"]).is_err());
    }
}
