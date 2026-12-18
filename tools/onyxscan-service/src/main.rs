//! `onyxscan-service`: Onyxscan without a window. Waits for the Scan button on the scanner and
//! saves every scan with the profile chosen on the panel; see the guide's "Headless" part.

use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand, ValueEnum};
use onyxscan_app::backup::IdentityPlan;
use onyxscan_app::core::{AppDirs, Core};
use onyxscan_app::diag::{self, Secret};
use onyxscan_app::i18n;
use onyxscan_app::profiles::{Destination, Format, Profile};
use onyxscan_app::secrets::MemoryStore;
use onyxscan_app::settings::Settings;
use onyxscan_automation::{DEFAULT_API_PORT, Hub, api, mqtt};
use onyxscan_net::Endpoint;
use onyxscan_service::client;
use onyxscan_service::config::{self, EnvSecrets, Report};
use onyxscan_service::service::{self, Fallback, Options};
use tokio::sync::watch;

#[cfg(feature = "fake")]
mod fake;

#[derive(Parser)]
#[command(
    name = "onyxscan-service",
    version,
    about = "Onyxscan without a window: waits for the Scan button on the ScanSnap iX1600 and saves \
             every scan with the profile chosen on its panel"
)]
struct Cli {
    /// Folder with settings.json, identity.json and the log (default: ~/.config/onyxscan); the
    /// service writes into it
    #[arg(long, env = "ONYXSCAN_CONFIG", global = true)]
    config: Option<PathBuf>,
    /// The scanner's IPv4 address (default: search the network, remember the address found)
    #[arg(long, env = "ONYXSCAN_IP", global = true)]
    ip: Option<Ipv4Addr>,
    /// File with Paperless-ngx tokens and PDF passwords, readable by its owner only (default:
    /// secrets.json in the configuration folder, if it is there)
    #[arg(long, env = "ONYXSCAN_SECRETS", global = true)]
    secrets: Option<PathBuf>,
    /// Offer the scanner on the local network as an AirScan (eSCL) scanner, for iPhone, iPad,
    /// Mac, Linux (SANE airscan) and Windows. No password: anyone on the local network can scan
    #[arg(long, env = "ONYXSCAN_ESCL", value_enum, default_value_t = Switch::On, global = true)]
    escl: Switch,
    /// AirScan port (default: 8080, or a free one when it is taken)
    #[arg(long, env = "ONYXSCAN_ESCL_PORT", global = true)]
    escl_port: Option<u16>,
    /// AirScan only on this address of this machine (default: every address)
    #[arg(long, env = "ONYXSCAN_ESCL_BIND", global = true)]
    escl_bind: Option<IpAddr>,
    /// The scanner's name on phones and computers
    #[arg(long, env = "ONYXSCAN_ESCL_NAME", default_value = onyxscan_escl::DEFAULT_NAME, global = true)]
    escl_name: String,
    /// Let AirScan clients from outside the local network in (refused by default)
    #[arg(long, env = "ONYXSCAN_ESCL_ANY_SOURCE", global = true)]
    escl_any_source: bool,
    /// The local API for scripts and `onyxscan-service scan` / `status` (bearer token; the token
    /// is made at the first start and kept in the secrets file)
    #[arg(long, env = "ONYXSCAN_API", value_enum, default_value_t = Switch::Off, global = true)]
    api: Switch,
    /// The API's port
    #[arg(long, env = "ONYXSCAN_API_PORT", default_value_t = DEFAULT_API_PORT, global = true)]
    api_port: u16,
    /// The API's address: 127.0.0.1 is this machine only; another address lets scripts on
    /// other machines in (with the token)
    #[arg(
        long,
        env = "ONYXSCAN_API_BIND",
        default_value = "127.0.0.1",
        global = true
    )]
    api_bind: IpAddr,
    /// Publish to this MQTT broker with Home Assistant discovery: mqtt://host:1883, or
    /// mqtts://host:8883 with TLS (default: no MQTT)
    #[arg(long, env = "ONYXSCAN_MQTT", global = true)]
    mqtt: Option<String>,
    /// The user name at the MQTT broker (the password: ONYXSCAN_MQTT_PASSWORD or
    /// "mqtt_password" in the secrets file)
    #[arg(long, env = "ONYXSCAN_MQTT_USER", global = true)]
    mqtt_user: Option<String>,
    /// A certificate authority (PEM file) for mqtts://, besides the system's
    #[arg(long, env = "ONYXSCAN_MQTT_CA", global = true)]
    mqtt_ca: Option<PathBuf>,
    /// Home Assistant's discovery prefix
    #[arg(long, env = "ONYXSCAN_MQTT_DISCOVERY_PREFIX", default_value = mqtt::DEFAULT_DISCOVERY_PREFIX, global = true)]
    mqtt_discovery_prefix: String,
    #[arg(long, default_value_t = 53219, hide = true, global = true)]
    control_port: u16,
    #[arg(long, default_value_t = 53218, hide = true, global = true)]
    scan_port: u16,
    #[arg(long, default_value_t = 52217, hide = true, global = true)]
    discovery_port: u16,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Switch {
    On,
    Off,
}

#[derive(Subcommand)]
enum Command {
    /// Wait for the Scan button and save every scan, until stopped (the default)
    Run,
    /// Add Onyxscan as a user on the scanner; then choose "Onyxscan" on the panel and pair again
    /// to write the profiles there
    Pair,
    /// Take the settings from a backup of the desktop app ("Back up" in its settings)
    Import {
        /// The backup file (.json)
        file: PathBuf,
        /// Take the desktop app's pairing as well: the panel keeps its "Onyxscan" user and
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
    let core = core.with_secret_store(store);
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
    let mut report = config::check_profiles(&s, store);
    for k in filled.unknown {
        report.warnings.push(format!(
            "the secrets file names \"{k}\", which is no profile"
        ));
    }
    Ok(report)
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

fn escl_config(cli: &Cli) -> onyxscan_escl::Config {
    onyxscan_escl::Config {
        bind: cli.escl_bind,
        port: cli.escl_port,
        name: cli.escl_name.clone(),
        any_source: cli.escl_any_source,
        announce: true,
    }
}

/// One line about the AirScan (eSCL) server for `check`.
fn describe_escl(cli: &Cli) -> String {
    if cli.escl == Switch::Off {
        return "off".to_owned();
    }
    let port = match cli.escl_port {
        Some(p) => p.to_string(),
        None => format!("{} (or a free one)", onyxscan_escl::DEFAULT_PORT),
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
    format!("on as \"{}\", port {port}, {on}, {from}", cli.escl_name)
}

/// Starts the AirScan (eSCL) server unless it is switched off. A failure is only logged: the
/// Scan button works without it.
async fn start_escl(cli: &Cli, dir: &Path, core: &Arc<Core>) -> Option<onyxscan_escl::Running> {
    if cli.escl == Switch::Off {
        core.log().info("AirScan (eSCL): off");
        return None;
    }
    match onyxscan_escl::start(core.clone(), dir, &escl_config(cli)).await {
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
    let token = onyxscan_automation::new_token()?;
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
        uuid: onyxscan_automation::installation_uuid(dir)?,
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
                "API: scripts reach Onyxscan at port {}{}",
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

async fn run(cli: &Cli, dir: &Path) -> u8 {
    if let Err(e) = config::check_settings_file(dir).and_then(|()| config::check_identity(dir)) {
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
    let store = config::new_store();
    let ep = scanner(cli, dir).await;
    let fixed = ep.is_some();
    let core = Arc::new(build_core(dir, ep, store.clone()));
    // the same redacted lines as logs/onyxscan.log, for the journal or `docker logs`
    let journal = std::env::var_os("JOURNAL_STREAM").is_some();
    core.log().mirror(Box::new(std::io::stdout()), journal);
    diag::install_panic_hook(core.log().clone());
    let report = match secrets_and_check(&core, &file, &store) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Error: {e}");
            return CONFIG_ERROR;
        }
    };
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
    let mqtt_cfg = match mqtt_config(cli, dir, &file) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error: {e}");
            return CONFIG_ERROR;
        }
    };
    let s = core.settings();
    let on = |b: bool| if b { "on" } else { "off" };
    core.log().info(format!(
        "service {} started: {} profiles, profiles on the panel {}, scanner {}, fallback folder \"{}\"",
        env!("CARGO_PKG_VERSION"),
        s.profiles.len(),
        on(s.panel_profiles),
        if fixed {
            "at a fixed address"
        } else {
            "searched on the network"
        },
        diag::folder_name(&config::fallback_folder(dir)),
    ));
    if cfg!(not(windows)) && s.profiles.iter().any(|p| p.ocr || p.auto_rotate) && !tesseract_found()
    {
        core.log().warn(
            "text recognition: the tesseract program is not installed; PDFs get no text layer \
             and pages are not turned upright",
        );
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
    let escl = start_escl(cli, dir, &core).await;
    let api = start_api(cli, &hub, token).await;
    let mqtt = match mqtt_cfg.map(|c| mqtt::start(hub.clone(), &c)).transpose() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("Error: MQTT: {e}");
            return CONFIG_ERROR;
        }
    };
    let (tx, rx) = watch::channel(false);
    let opts = Options::default();
    let mut svc = {
        let hub = hub.clone();
        tokio::spawn(async move { service::run(&hub, rx, &opts).await })
    };
    let stop_servers = async |escl: Option<onyxscan_escl::Running>, api: Option<api::Running>| {
        if let Some(e) = escl {
            e.stop().await;
        }
        if let Some(a) = api {
            a.stop().await;
        }
    };
    tokio::select! {
        r = &mut svc => {
            core.log().error(format!("service: the loop ended by itself: {r:?}"));
            stop_servers(escl, api).await;
            if let Some(m) = mqtt {
                m.stop().await;
            }
            return FAILED;
        }
        () = signals.next() => {}
    }
    core.log()
        .info("service: stop signal; a running scan is finished and saved first");
    stop_servers(escl, api).await;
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
    // last: Home Assistant hears of the last scan, then "offline"
    if let Some(m) = mqtt {
        m.stop().await;
    }
    code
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
    let core = build_core(dir, scanner(cli, dir).await, config::new_store());
    match to_the_end(core.pair()).await {
        Ok(o) if o.profile_written => {
            println!("Paired, and the profiles are on the scanner's panel. Start the service now.");
            0
        }
        Ok(_) => {
            println!(
                "Paired. On the scanner's touch panel tap the user name at the top, choose \
                 \"Onyxscan\", then run `onyxscan-service pair` again to put the profiles there."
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
    if !(p.sends_to_paperless() && p.destination == Destination::Paperless) {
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
                        "Pairing taken over: the panel keeps its \"Onyxscan\" user and profiles. \
                         Use only the service or the desktop app with the scanner, not both."
                    ),
                    IdentityPlan::Same => println!("The pairing is the same as before."),
                    IdentityPlan::Kept => println!(
                        "Note: this folder has a pairing of its own already; it stays (the \
                         backup's was not taken)."
                    ),
                    IdentityPlan::None => {
                        println!("Note: the backup holds no pairing; run `onyxscan-service pair`.")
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
            // one folder instead of the desktop's folders; Paperless-ngx stays
            p.targets.retain(|t| t.path().is_none());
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
    println!("Next: `onyxscan-service check`.");
    0
}

fn check(cli: &Cli, dir: &Path) -> u8 {
    println!("Configuration folder: {}", dir.display());
    if let Err(e) = config::check_settings_file(dir) {
        eprintln!("Error: {e}");
        return CONFIG_ERROR;
    }
    let mut report = Report::default();
    let paired = config::check_identity(dir);
    if let Err(e) = &paired {
        report.errors.push(e.clone());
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
    println!("Paired: {}", if paired.is_ok() { "yes" } else { "no" });
    match cli.ip {
        Some(ip) => println!("Scanner: {ip}"),
        None => println!("Scanner: searched on the network"),
    }
    println!(
        "Profiles ({}; {}):",
        s.profiles.len(),
        if s.panel_profiles {
            "all on the panel, the Scan button uses the one chosen there"
        } else {
            "the panel shows \"Onyxscan\", the Scan button uses the active profile"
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
    println!("AirScan (eSCL): {}", describe_escl(cli));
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
            "no API token: start the service with ONYXSCAN_API=on once (it stores one in {}), \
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

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let dir = config_dir(&cli);
    let code = match &cli.command {
        None | Some(Command::Run) => run(&cli, &dir).await,
        Some(Command::Pair) => pair(&cli, &dir).await,
        Some(Command::Import {
            file,
            with_identity,
            folder,
        }) => import(&dir, file, *with_identity, folder.as_deref()),
        Some(Command::Check) => check(&cli, &dir),
        Some(Command::Scan { profile, json }) => {
            ask(&cli, &dir, Some(profile.as_deref()), *json).await
        }
        Some(Command::Status { json }) => ask(&cli, &dir, None, *json).await,
    };
    ExitCode::from(code)
}
