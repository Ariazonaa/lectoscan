//! `lectoscan`: scan with a ScanSnap over Wi-Fi or USB.

use std::fmt;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{CommandFactory as _, Parser, Subcommand};
use lectoscan_device::Link;
use lectoscan_net::Found;
use lectoscan_net::{
    Endpoint, Error, Identity, NetworkFolder, Page, PairReport, PanelProfile, ScanSettings,
    Session, Step, Trigger, Trust, pair, panel_prof_id, parse_address, selected_profile,
    write_profiles,
};
use lectoscan_proto::probe::{Discovery, ReplyFormat};
use lectoscan_proto::scsi::Side;

mod capture;
mod usb;

#[derive(Parser)]
#[command(
    name = "lectoscan",
    version,
    about = "Scan with a ScanSnap over Wi-Fi or USB"
)]
struct Cli {
    /// The scanner's IPv4 address (otherwise the remembered address or a search on the network)
    #[arg(long)]
    ip: Option<Ipv4Addr>,
    /// Use the scanner on the USB cable or fail (without it: USB if a scanner is plugged in and its
    /// Wi-Fi is off, else Wi-Fi). Windows and Linux; nothing to pair
    #[arg(long, conflicts_with_all = ["ip", "no_usb"])]
    usb: bool,
    /// Do not look for a scanner on USB
    #[arg(long)]
    no_usb: bool,
    /// File with Lectoscan's own identity (`pair` creates it if it is missing)
    #[arg(long, default_value = "captures/lectoscan-identity.json")]
    identity: PathBuf,
    /// Folder for the JPEG files
    #[arg(long, default_value = "captures/cli")]
    out: PathBuf,
    #[arg(long, default_value_t = 53219, hide = true)]
    control_port: u16,
    #[arg(long, default_value_t = 53218, hide = true)]
    scan_port: u16,
    #[arg(long, default_value_t = 52217, hide = true)]
    discovery_port: u16,
    #[arg(long, default_value_t = 443, hide = true)]
    https_port: u16,
    #[command(subcommand)]
    command: Command,
}

fn parse_dpi(s: &str) -> Result<u16, String> {
    match s {
        "150" => Ok(150),
        "200" => Ok(200),
        "300" => Ok(300),
        "600" => Ok(600),
        _ => Err("allowed are 150, 200, 300 or 600".into()),
    }
}

#[derive(clap::Args, Clone, Copy)]
struct ScanArgs {
    /// Save in grayscale (default: color; the scanner sends color, the PC converts)
    #[arg(long, alias = "grau")]
    gray: bool,
    /// Resolution in dpi
    #[arg(long, default_value_t = 300, value_parser = parse_dpi)]
    dpi: u16,
    /// Keep the front sides only
    #[arg(long, alias = "einseitig")]
    front_only: bool,
    /// Switch the scanner's double feed detection (ultrasonic) off for this scan
    #[arg(long)]
    no_double_feed: bool,
}

impl ScanArgs {
    fn settings(self) -> ScanSettings {
        ScanSettings {
            color: !self.gray,
            dpi: self.dpi,
            duplex: !self.front_only,
            double_feed: !self.no_double_feed,
        }
    }
}

#[derive(Subcommand)]
enum Command {
    /// Scan once from the PC (default: color, 300 dpi, both sides)
    Scan(ScanArgs),
    /// Wait for the Scan button on the scanner and scan each time, until Ctrl+C
    Listen(ScanArgs),
    /// Show paper and button request
    Status,
    /// Show the scanner's model, firmware and page counters (never its serial number)
    Info,
    /// Add Lectoscan as a user of its own on the scanner (creates the identity if it is missing)
    Pair,
    /// Search for scanners on the network and USB and list them
    Find {
        /// Print every reply of any ScanSnap model with dialect, ports and a redacted hex dump
        /// (for reporting a model Lectoscan does not support yet)
        #[arg(long)]
        all: bool,
    },
    /// Show users and profiles on the scanner (read only)
    #[command(alias = "liste")]
    Users,
    /// Lectoscan's profiles on the scanner's touch panel
    #[command(subcommand)]
    Panel(PanelCommand),
    /// Analyse a packet capture, or make a copy that is safe to post (needs no scanner)
    #[command(subcommand)]
    Capture(CaptureCommand),
    /// Print a script that completes commands and options with the Tab key
    Completions {
        /// The shell to print it for
        shell: clap_complete::Shell,
    },
}

#[derive(Subcommand)]
enum PanelCommand {
    /// Write Lectoscan's profiles for the panel, in this order, in place of the ones written
    /// before. Backs up the user list to --out first; Lectoscan must be the user selected on the
    /// panel. Other users' profiles stay as they are.
    Write {
        /// A profile as NAME[:DPI[:color|gray[:both|front[:ICON]]]], e.g.
        /// "Document:300:color:both:7" (defaults: 300 dpi, color, both sides, icon 7). ICON is the
        /// panel's icon number, 1 to 30 (ScanSnap Home's: 7 document, 2 business card, 12 photo,
        /// 24 receipt, 15 magazine). The first one keeps the identity's profile ID,
        /// which scans started from the PC select.
        #[arg(required = true, value_parser = parse_panel_spec)]
        profiles: Vec<PanelSpec>,
        /// A profile the scanner saves with by itself, no computer needed (iX1600, iX2500), as
        /// PROFILE=//SERVER/SHARE[/FOLDER], e.g. "NAS:300:color:both=//192.168.1.20/scans". The
        /// password comes from the environment variable LECTOSCAN_FOLDER_PASSWORD. The scanner
        /// keeps it so that others on the network can read it: use an account of its own that
        /// may only write to this folder.
        #[arg(long = "folder", value_parser = parse_folder_spec)]
        folders: Vec<FolderSpec>,
        /// The user name for the network folders
        #[arg(long, requires = "folders")]
        folder_user: Option<String>,
        /// Keep blank sides in the network folders' files
        #[arg(long, requires = "folders")]
        folder_keep_blank: bool,
        /// Turn every page saved to a network folder by 180 degrees
        #[arg(long, requires = "folders")]
        folder_turn: bool,
    },
    /// Show the profile selected on the panel (read only)
    Current,
}

/// One profile from the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PanelSpec {
    name: String,
    dpi: u16,
    color: bool,
    duplex: bool,
    icon: u16,
}

/// The panel icon when the command line gives none (the document icon).
const DEFAULT_PANEL_ICON: u16 = 7;
/// The highest panel icon number accepted.
const MAX_PANEL_ICON: u16 = 30;

fn parse_panel_spec(s: &str) -> Result<PanelSpec, String> {
    let mut parts = s.split(':');
    let name = parts.next().unwrap_or_default().trim();
    if name.is_empty() {
        return Err("the profile needs a name".into());
    }
    let dpi = parts.next().map_or(Ok(300), parse_dpi)?;
    let color = match parts.next() {
        None | Some("color") => true,
        Some("gray") => false,
        Some(_) => return Err("color mode is color or gray".into()),
    };
    let duplex = match parts.next() {
        None | Some("both") => true,
        Some("front") => false,
        Some(_) => return Err("sides are both or front".into()),
    };
    let icon = match parts.next() {
        None => DEFAULT_PANEL_ICON,
        Some(i) => match i.trim().parse::<u16>() {
            Ok(n) if (1..=MAX_PANEL_ICON).contains(&n) => n,
            _ => return Err(format!("the icon is a number from 1 to {MAX_PANEL_ICON}")),
        },
    };
    if parts.next().is_some() {
        return Err("too many parts: NAME[:DPI[:color|gray[:both|front[:ICON]]]]".into());
    }
    Ok(PanelSpec {
        name: name.to_owned(),
        dpi,
        color,
        duplex,
        icon,
    })
}

/// One profile that saves to a network folder, from the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FolderSpec {
    profile: PanelSpec,
    server: String,
    path: String,
}

fn parse_folder_spec(s: &str) -> Result<FolderSpec, String> {
    let (profile, address) = s
        .split_once('=')
        .ok_or("write PROFILE=//SERVER/SHARE[/FOLDER]")?;
    let (server, path) = parse_address(address).map_err(|e| e.to_string())?;
    Ok(FolderSpec {
        profile: parse_panel_spec(profile)?,
        server,
        path,
    })
}

/// Adds the network folder profiles to `profiles`.
fn add_folders(
    id: &Identity,
    profiles: &mut Vec<PanelProfile>,
    specs: &[FolderSpec],
    account: (&str, &str),
    (drop_blank, turn): (bool, bool),
) -> Result<(), Failure> {
    for f in specs {
        let s = &f.profile;
        if profiles.iter().any(|p| p.name == s.name) {
            return Err(Failure::Io(format!(
                "profile name \"{}\" given twice; names must differ",
                s.name
            )));
        }
        let prof_id = panel_prof_id(&id.prof_id, &format!("cli-folder:{}", s.name));
        profiles.push(PanelProfile {
            icon_id: u32::from(s.icon),
            folder: Some(NetworkFolder {
                server: f.server.clone(),
                path: f.path.clone(),
                user: account.0.to_owned(),
                password: account.1.to_owned(),
                drop_blank,
                turn,
            }),
            ..PanelProfile::new(&prof_id, &s.name, s.dpi, s.color, s.duplex)
        });
    }
    Ok(())
}

/// The panel profiles for `specs`: the first keeps the identity's profile ID, the others get one
/// derived from their name, so writing the same names again replaces them.
fn panel_profiles(id: &Identity, specs: &[PanelSpec]) -> Result<Vec<PanelProfile>, Failure> {
    let mut out: Vec<PanelProfile> = Vec::new();
    for (i, s) in specs.iter().enumerate() {
        if specs[..i].iter().any(|o| o.name == s.name) {
            return Err(Failure::Io(format!(
                "profile name \"{}\" given twice; names must differ",
                s.name
            )));
        }
        let prof_id = if i == 0 {
            id.prof_id.clone()
        } else {
            panel_prof_id(&id.prof_id, &format!("cli:{}", s.name))
        };
        out.push(PanelProfile {
            icon_id: u32::from(s.icon),
            ..PanelProfile::new(&prof_id, &s.name, s.dpi, s.color, s.duplex)
        });
    }
    Ok(out)
}

#[derive(Subcommand)]
enum CaptureCommand {
    /// Summarise a capture: discovery, control calls, scan commands, status and images
    #[command(alias = "analyze")]
    Analyse {
        /// The capture (.pcapng or .pcap)
        file: PathBuf,
        /// The scanner's address, if it is not found by its ports (can be given more than once)
        #[arg(long)]
        scanner: Vec<Ipv4Addr>,
        /// Folder to save the scanned images in (scanN-sideXX.jpg)
        #[arg(long)]
        images: Option<PathBuf>,
        /// File to save identifiers and raw blocks in (host MAC and ID, JSON calls); keep it private
        #[arg(long)]
        ids: Option<PathBuf>,
    },
    /// Write a copy without serial numbers, addresses, IDs, names and image content, to post
    /// it in a public issue
    Redact {
        /// The capture (.pcapng or .pcap)
        input: PathBuf,
        /// The redacted copy (same format)
        output: PathBuf,
        /// The scanner's address, if it is not found by its ports (can be given more than once)
        #[arg(long)]
        scanner: Vec<Ipv4Addr>,
    },
}

fn run_capture(c: &CaptureCommand) -> Result<(), Failure> {
    match c {
        CaptureCommand::Analyse {
            file,
            scanner,
            images,
            ids,
        } => capture::run_analyse(file, scanner, images.as_deref(), ids.as_deref()),
        CaptureCommand::Redact {
            input,
            output,
            scanner,
        } => capture::run_redact(input, output, scanner),
    }
    .map_err(Failure::Io)
}

#[derive(Debug)]
enum Failure {
    Net(Error),
    Io(String),
    NotFound,
    Usb(usb::Problem),
}

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        Failure::Net(e)
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Net(e) => e.fmt(f),
            Failure::Io(s) => f.write_str(s),
            Failure::Usb(p) => p.fmt(f),
            Failure::NotFound => f.write_str(
                "scanner not found: switched on and on the same network? Otherwise give it with --ip",
            ),
        }
    }
}

impl Failure {
    fn exit_code(&self) -> u8 {
        match self {
            Failure::Net(Error::FeederEmpty) => 2,
            Failure::Net(
                Error::Busy | Error::NotSelected | Error::Unreachable(_) | Error::Timeout(_),
            ) => 3,
            Failure::NotFound | Failure::Usb(_) => 3,
            Failure::Net(_) | Failure::Io(_) => 4,
        }
    }
}

/// `YYYYMMDD-HHMMSS` in local time, UTC if the local offset is unknown.
fn timestamp() -> String {
    let t = time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

/// Writes the pages and returns the number of files.
fn save(out: &Path, pages: &[Page]) -> Result<usize, Failure> {
    let io = |e: std::io::Error| Failure::Io(format!("file error: {e}"));
    std::fs::create_dir_all(out).map_err(io)?;
    let stamp = timestamp();
    for p in pages {
        let side = match p.side {
            Side::Front => "front",
            Side::Back => "back",
        };
        // never overwrite: two scans in the same second get a counter
        let path = create_unique(
            out,
            &format!("{stamp}-sheet{}-{side}", p.sheet),
            "jpg",
            &p.jpeg,
        )
        .map_err(io)?;
        println!(
            "Sheet {} {}: {} ({}x{}, {} KB)",
            p.sheet,
            if p.side == Side::Front {
                "front"
            } else {
                "back"
            },
            path.display(),
            p.width,
            p.height,
            p.jpeg.len() / 1000
        );
    }
    Ok(pages.len())
}

fn summary(pages: usize) {
    println!("Done: {pages} pages saved.");
}

fn warn_untested(settings: ScanSettings) {
    if !settings.is_verified() {
        eprintln!(
            "Note: this setting is untested on the iX1600 (150, 200, 300 and 600 dpi are tested)."
        );
    }
}

/// Converts the pages to greyscale when the settings ask for grey: the scanner always sends
/// colour. A page that cannot be converted stays in colour, with a note.
fn to_gray(settings: ScanSettings, mut pages: Vec<Page>) -> Vec<Page> {
    if !settings.needs_gray_conversion() {
        return pages;
    }
    for p in &mut pages {
        match lectoscan_doc::page::gray_jpeg(&p.jpeg) {
            Ok(mut jpeg) => {
                // the new file does not know its resolution yet
                lectoscan_doc::page::mark_dpi(&mut jpeg, settings.dpi);
                p.jpeg = jpeg;
            }
            Err(e) => eprintln!("Sheet {}: stays in color ({e})", p.sheet),
        }
    }
    pages
}

async fn run(s: &mut Link, cli: &Cli) -> Result<(), Failure> {
    match cli.command {
        Command::Scan(args) => {
            let settings = args.settings();
            warn_untested(settings);
            let done = s.scan(settings, Trigger::Pc).await;
            print_warnings(s);
            match done {
                Ok(pages) => summary(save(&cli.out, &to_gray(settings, pages))?),
                Err(Error::Partial { pages, cause }) => {
                    let n = save(&cli.out, &to_gray(settings, pages))?;
                    println!("{n} pages saved before the scan stopped.");
                    status_after_error(s, &cause).await;
                    return Err(Failure::Net(*cause));
                }
                Err(e) => {
                    status_after_error(s, &e).await;
                    return Err(e.into());
                }
            }
        }
        Command::Listen(args) => {
            let settings = args.settings();
            warn_untested(settings);
            println!("Waiting for the Scan button (Ctrl+C ends) ...");
            let mut total = 0;
            loop {
                s.wait_for_button().await?;
                let done = s.scan(settings, Trigger::Button).await;
                print_warnings(s);
                match done {
                    Ok(pages) => total += save(&cli.out, &to_gray(settings, pages))?,
                    Err(Error::FeederEmpty) => println!("No paper in the feeder."),
                    Err(Error::Partial { pages, cause }) => {
                        total += save(&cli.out, &to_gray(settings, pages))?;
                        eprintln!("Error: {cause}");
                        status_after_error(s, &cause).await;
                    }
                    // e.g. a jam on the first sheet: report it and keep waiting, like a partial batch
                    Err(e @ Error::Scanner(_)) => {
                        eprintln!("Error: {e}");
                        status_after_error(s, &e).await;
                    }
                    Err(e) => return Err(e.into()),
                }
                println!("{total} pages in all. Waiting for the Scan button ...");
            }
        }
        Command::Pair
        | Command::Find { .. }
        | Command::Users
        | Command::Panel(_)
        | Command::Capture(_)
        | Command::Completions { .. } => {
            unreachable!("handled before the session opens")
        }
        Command::Info => {
            let (model, firmware) = s.device().map_or_else(
                || ("not named".to_owned(), "not named".to_owned()),
                |d| {
                    (
                        printable(&format!("{} {}", d.vendor, d.product)),
                        printable(&d.revision),
                    )
                },
            );
            println!("Model: {model}");
            println!("Firmware: {firmware}");
            if s.is_usb() {
                println!("Page counters: not available over USB");
                return Ok(());
            }
            let c = s.read_counters().await?;
            println!("Sheets in total: {}", c.total);
            // which of the two is the roller set and which the cleaning counter is not known yet
            println!("Counter 2: {}", c.counter_b);
            println!("Counter 3: {}", c.counter_c);
        }
        Command::Status => {
            let st = s.status().await?;
            let yn = |b: bool| if b { "yes" } else { "no" };
            println!("Paper in the feeder: {}", yn(st.paper_loaded()));
            println!("Button press requested: {}", yn(st.button_requested()));
            println!("Double feed reported: {}", yn(st.double_feed()));
            println!("Error code: {:02x}", st.error_code());
        }
    }
    Ok(())
}

/// After the scanner refused a scan: what its status says about a double feed, for the report
/// (the status bits are read as the SANE backend does for the older Fujitsu scanners and were
/// not seen on the iX1600 yet).
async fn status_after_error(s: &mut Link, e: &Error) {
    if !matches!(e, Error::Scanner(_)) {
        return;
    }
    match s.status().await {
        Ok(st) => eprintln!(
            "Status after the error: double feed reported {}, error code {:02x}",
            if st.double_feed() { "yes" } else { "no" },
            st.error_code()
        ),
        Err(e) => eprintln!("Status after the error not read: {e}"),
    }
}

/// What the scanner refused of the settings (USB only).
fn print_warnings(s: &mut Link) {
    for w in s.take_warnings() {
        eprintln!("Note: {w}");
    }
}

/// Loads the identity, or creates and saves a new one if the file does not exist.
fn own_identity(cli: &Cli, scanner_ip: Ipv4Addr) -> Result<Identity, Failure> {
    if cli.identity.exists() {
        return Ok(Identity::load(&cli.identity)?);
    }
    let mac = lectoscan_net::host::adapter_mac(scanner_ip)
        .unwrap_or_else(lectoscan_net::host::random_mac);
    let id = Identity::generate(mac);
    if let Some(dir) = cli.identity.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| Failure::Io(format!("file error: {e}")))?;
    }
    id.save_new(&cli.identity)?;
    println!("New identity created: {}", cli.identity.display());
    Ok(id)
}

/// Writes `data` to `<dir>/<stem>.<ext>`, or `<stem>-2.<ext>`, `-3`, … if that exists. Never overwrites.
fn create_unique(dir: &Path, stem: &str, ext: &str, data: &[u8]) -> std::io::Result<PathBuf> {
    create_unique_with(dir, stem, ext, |f| std::io::Write::write_all(f, data))
}

/// Like [`create_unique`], with the writing done by `write`; a failed write removes the
/// partial file, so no half scan or backup is left behind.
fn create_unique_with(
    dir: &Path,
    stem: &str,
    ext: &str,
    mut write: impl FnMut(&mut std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<PathBuf> {
    for n in 1..1000 {
        let name = if n == 1 {
            format!("{stem}.{ext}")
        } else {
            format!("{stem}-{n}.{ext}")
        };
        let path = dir.join(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                return match write(&mut f) {
                    Ok(()) => Ok(path),
                    Err(e) => {
                        drop(f);
                        let _ = std::fs::remove_file(&path);
                        Err(e)
                    }
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("too many files with the same name"))
}

fn save_backup(out: &Path, json: &str) -> Result<PathBuf, Error> {
    let io = |e: std::io::Error| Error::Backup(e.to_string());
    std::fs::create_dir_all(out).map_err(io)?;
    create_unique(
        out,
        &format!("backup-users-{}", timestamp()),
        "json",
        json.as_bytes(),
    )
    .map_err(io)
}

/// Awaits `fut` to the end: Ctrl+C must not cut a write to the user list short, the scanner would
/// stay on "Wird verarbeitet".
async fn to_the_end<T>(fut: impl std::future::Future<Output = T>) -> T {
    tokio::pin!(fut);
    loop {
        tokio::select! {
            r = &mut fut => break r,
            _ = tokio::signal::ctrl_c() => {
                eprintln!("Please wait: pairing is being finished cleanly ...");
            }
        }
    }
}

/// Runs pairing; the flag says whether pairing got as far as the backup (and so may have touched
/// the scanner). Only when it did not is a retry at another address safe.
async fn run_pair(ep: Endpoint, cli: &Cli) -> (Result<PairReport, Failure>, bool) {
    let id = match own_identity(cli, ep.ip) {
        Ok(id) => id,
        Err(f) => return (Err(f), false),
    };
    let mut backup = None;
    let report = to_the_end(pair(ep, &id, |json| {
        backup = Some(save_backup(&cli.out, json)?);
        Ok(())
    }))
    .await;
    if let Some(path) = &backup {
        println!("Backup of the user list: {}", path.display());
    }
    (report.map_err(Failure::from), backup.is_some())
}

fn print_pair(r: &PairReport) {
    println!(
        "Paired: {} users, {} profiles for the selected user.",
        r.users, r.profiles
    );
    if !r.read_back {
        println!(
            "Note: the list was written but could not be read back afterwards; the numbers come from the list as written."
        );
    }
    if r.profile_written {
        println!(
            "Profile \"Lectoscan\" written. Done: `lectoscan scan` and `lectoscan listen` work now."
        );
    } else {
        println!(
            "Next step: tap the user name at the top of the display, choose \"Lectoscan\", then run `lectoscan pair` again."
        );
    }
}

/// Writes the panel profiles after a backup of the user list.
async fn run_panel_write(
    cli: &Cli,
    specs: &[PanelSpec],
    folders: &[FolderSpec],
    user: Option<&str>,
    look: (bool, bool),
) -> Result<(), Failure> {
    let id = Identity::load(&cli.identity)?;
    let mut profiles = panel_profiles(&id, specs)?;
    if !folders.is_empty() {
        let password = std::env::var("LECTOSCAN_FOLDER_PASSWORD").unwrap_or_default();
        if user.is_some() && password.is_empty() {
            return Err(Failure::Io(
                "put the network folder's password into LECTOSCAN_FOLDER_PASSWORD".into(),
            ));
        }
        add_folders(
            &id,
            &mut profiles,
            folders,
            (user.unwrap_or_default(), &password),
            look,
        )?;
    }
    let (ip, _) = resolve_ip(cli).await?;
    let model = lectoscan_net::model_at(endpoint(cli, ip), id.host_mac, None).await;
    if model.is_ok_and(|m| m.api == lectoscan_proto::model::Api::Https) {
        return run_panel_write_ix2500(cli, ip, &id, specs, &profiles).await;
    }
    refuse_on_ix2500(cli, ip, &id, "profiles on the panel").await?;
    let mut backup = None;
    let report = to_the_end(write_profiles(endpoint(cli, ip), &id, &profiles, |json| {
        backup = Some(save_backup(&cli.out, json)?);
        Ok(())
    }))
    .await;
    if let Some(path) = &backup {
        println!("Backup of the user list: {}", path.display());
    }
    let r = report?;
    remember_ip(cli, ip);
    println!(
        "Written: {} Lectoscan profiles for the panel ({} profiles for the selected user in all).",
        profiles.len(),
        r.profiles
    );
    for p in &profiles {
        println!(
            "  {} ({} dpi, {}, {})",
            p.name,
            p.dpi,
            if p.color { "color" } else { "gray" },
            if p.duplex { "both sides" } else { "front only" }
        );
        if let Some(f) = &p.folder {
            println!(
                "    the scanner saves by itself to //{}{}",
                f.server, f.path
            );
        }
    }
    if !folders.is_empty() {
        println!(
            "Note: anyone on your network can read the folder's password from the scanner. Use an account that may only write there."
        );
    }
    if !r.read_back {
        println!(
            "Note: the list was written but could not be read back afterwards; the numbers come from the list as written."
        );
    }
    Ok(())
}

/// [`run_panel_write`] on an iX2500: Lectoscan stands on its panel with the one profile pairing
/// installed, so only that one may be named; the network folders go next to it. No user list
/// to back up there: the scanner replaces only this computer's profiles.
async fn run_panel_write_ix2500(
    cli: &Cli,
    ip: Ipv4Addr,
    id: &Identity,
    specs: &[PanelSpec],
    profiles: &[PanelProfile],
) -> Result<(), Failure> {
    let folders: Vec<PanelProfile> = profiles
        .iter()
        .filter(|p| p.folder.is_some())
        .cloned()
        .collect();
    if specs.len() > 1 {
        return Err(Failure::Net(Error::NotSupported {
            model: lectoscan_proto::model::IX2500.name,
            what: "profiles on the panel",
        }));
    }
    let written = to_the_end(lectoscan_net::ix2500::write_folders(
        endpoint(cli, ip),
        id,
        &trust(cli),
        &folders,
    ))
    .await?;
    remember_ip(cli, ip);
    println!(
        "{}: Lectoscan's profile and {} network folders for the panel of the {}.",
        if written {
            "Written"
        } else {
            "Already on the scanner, nothing written"
        },
        folders.len(),
        lectoscan_proto::model::IX2500.name
    );
    for p in &folders {
        if let Some(f) = &p.folder {
            println!(
                "  {} ({} dpi, {}, {})",
                p.name,
                p.dpi,
                if p.color { "color" } else { "gray" },
                if p.duplex { "both sides" } else { "front only" }
            );
            println!(
                "    the scanner saves by itself to //{}{}",
                f.server, f.path
            );
        }
    }
    if folders
        .iter()
        .any(|p| p.folder.as_ref().is_some_and(|f| f.turn))
    {
        println!(
            "Note: the {} does not turn the pages of network folders yet; --folder-turn was left out.",
            lectoscan_proto::model::IX2500.name
        );
    }
    if !folders.is_empty() {
        println!(
            "Note: anyone on your network can read the folder's password from the scanner. Use an account that may only write there."
        );
    }
    Ok(())
}

/// Prints the profile selected on the panel. Reads only.
async fn run_panel_current(cli: &Cli) -> Result<(), Failure> {
    let id = Identity::load(&cli.identity)?;
    let (ip, _) = resolve_ip(cli).await?;
    refuse_on_ix2500(cli, ip, &id, "the profile chosen on the panel").await?;
    match selected_profile(endpoint(cli, ip), &id).await? {
        Some(p) => {
            println!("Selected on the panel: {} ({})", p.name, p.prof_id);
            if let Some(owner) = &p.user_id {
                let whose = if *owner == id.user_id {
                    "Lectoscan on this PC"
                } else {
                    "another user"
                };
                println!("Owner: {whose}");
            }
        }
        None => println!("No profile selected on the panel."),
    }
    Ok(())
}

/// Folder for `scanner.json`: next to the identity file.
fn state_file(cli: &Cli) -> PathBuf {
    cli.identity
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .join("scanner.json")
}

fn remembered_ip(cli: &Cli) -> Option<Ipv4Addr> {
    let text = std::fs::read_to_string(state_file(cli)).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    v.get("ip")?.as_str()?.parse().ok()
}

fn remember_ip(cli: &Cli, ip: Ipv4Addr) {
    let _ = std::fs::write(
        state_file(cli),
        format!(
            "{{\"ip\":\"{ip}\"}}
"
        ),
    );
}

/// Where the probes go: `--ip` alone if given, else the broadcast addresses.
fn discovery_targets(cli: &Cli) -> Vec<std::net::SocketAddr> {
    match cli.ip {
        Some(ip) => vec![std::net::SocketAddr::from((ip, cli.discovery_port))],
        None => lectoscan_net::host::discovery_targets(cli.discovery_port),
    }
}

/// How long a search listens for replies.
const SEARCH_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Scanners on the network, supported ones (`ssNR` ScanSnaps) first.
async fn discover(cli: &Cli) -> Vec<Found> {
    lectoscan_net::find_scanners(&discovery_targets(cli), SEARCH_WAIT).await
}

/// The addresses of the scanners Lectoscan can connect to.
async fn discover_supported(cli: &Cli) -> Vec<Ipv4Addr> {
    discover(cli)
        .await
        .into_iter()
        .filter(Found::supported)
        .map(|f| f.ip)
        .collect()
}

/// `--ip`, else the remembered address, else the first scanner found. The flag says whether the
/// address came from memory (then a failed connect is retried with a fresh search).
async fn resolve_ip(cli: &Cli) -> Result<(Ipv4Addr, bool), Failure> {
    if let Some(ip) = cli.ip {
        return Ok((ip, false));
    }
    if let Some(ip) = remembered_ip(cli) {
        return Ok((ip, true));
    }
    discover_supported(cli)
        .await
        .first()
        .map(|ip| (*ip, false))
        .ok_or(Failure::NotFound)
}

fn endpoint(cli: &Cli, ip: Ipv4Addr) -> Endpoint {
    Endpoint {
        ip,
        control_port: cli.control_port,
        scan_port: cli.scan_port,
        discovery_port: cli.discovery_port,
        https_port: cli.https_port,
    }
}

/// The user list and the panel profiles of the `ssNR` models have no counterpart on the iX2500
/// yet, nor on the iX1300 (no panel, no users): says so instead of a connection error.
async fn refuse_on_ix2500(
    cli: &Cli,
    ip: Ipv4Addr,
    id: &Identity,
    what: &'static str,
) -> Result<(), Failure> {
    match lectoscan_net::model_at(endpoint(cli, ip), id.host_mac, None).await {
        // the iX2500 has none of it yet; the iX1300, iX500, iX100 and iX110 have no users or
        // panel
        Ok(m) if m.api != lectoscan_proto::model::Api::Ssnr => {
            Err(Failure::Net(Error::NotSupported {
                model: m.name,
                what,
            }))
        }
        _ => Ok(()),
    }
}

/// The iX2500 scanners this tool knows (pinned key, approval), next to the identity file.
fn trust(cli: &Cli) -> Trust {
    Trust::file(cli.identity.with_file_name("lectoscan-ix2500.json"))
}

/// What the older `VENS` models need: the host IDs that worked, next to the identity file, and
/// the Wi-Fi password from `LECTOSCAN_SCANNER_PASSWORD` (else the factory one).
fn vens_access(cli: &Cli) -> lectoscan_net::ix500::Access {
    lectoscan_net::ix500::Access::file(cli.identity.with_file_name("lectoscan-ix500.json"))
        .with_password(std::env::var("LECTOSCAN_SCANNER_PASSWORD").ok())
}

/// "Pairs" with an iX500, iX100 or iX110: one registration with its Wi-Fi password that has to
/// succeed.
async fn run_pair_ix500(
    ep: Endpoint,
    cli: &Cli,
    model: &'static lectoscan_proto::Model,
) -> Result<(), Failure> {
    let id = own_identity(cli, ep.ip)?;
    let p = lectoscan_net::ix500::pair(ep, &id, model, &vens_access(cli)).await?;
    remember_ip(cli, ep.ip);
    println!(
        "Paired with the {}: {}.",
        model.name,
        p.registered.describe()
    );
    println!("Done: `lectoscan scan` and `lectoscan listen` work now.");
    Ok(())
}

/// Pairs with an iX2500: pins its key on first use, asks for the approval on the touch panel,
/// registers this computer and installs the profile that lists it on the panel.
async fn run_pair_ix2500(ep: Endpoint, cli: &Cli) -> Result<(), Failure> {
    let id = own_identity(cli, ep.ip)?;
    let t = trust(cli);
    if t.serials().is_ok_and(|s| s.is_empty()) {
        println!(
            "Pinning the scanner's certificate on first use ({}).",
            t.path()
                .map_or_else(String::new, |p| p.display().to_string())
        );
    }
    println!(
        "Confirm on the scanner's touch panel that this computer may connect (up to 2 minutes) ..."
    );
    let p = to_the_end(lectoscan_net::ix2500::pair(ep, &id, &t)).await?;
    remember_ip(cli, ep.ip);
    println!(
        "Paired with the {}{}; certificate key SHA-256 {}.",
        lectoscan_proto::model::IX2500.name,
        if p.approved_now {
            ", approved on the touch panel"
        } else {
            ""
        },
        p.spki_sha256
    );
    if p.selected {
        println!("Done: `lectoscan scan` and `lectoscan listen` work now.");
    } else {
        println!(
            "Next step: choose \"Lectoscan\" on the scanner's touch panel (another computer is selected there)."
        );
    }
    Ok(())
}

/// "Pairs" with an iX1300: nothing is written to it. It must have a computer registered by ScanSnap
/// Home (Lectoscan reserves it with that host ID) and must be free; both are checked with a
/// reservation that is released at once.
async fn run_pair_ix1300(ep: Endpoint, cli: &Cli) -> Result<(), Failure> {
    let id = own_identity(cli, ep.ip)?;
    println!("Checking the computer ScanSnap Home registered on the scanner ...");
    let device = to_the_end(lectoscan_net::ix1300::check(ep, &id)).await?;
    remember_ip(cli, ep.ip);
    println!(
        "The {} is ready{}: it uses the computer ScanSnap Home registered, nothing was written to it.",
        lectoscan_proto::model::IX1300.name,
        device.map_or_else(String::new, |d| format!(" (firmware {})", d.revision))
    );
    println!("Done: `lectoscan scan` and `lectoscan listen` work now (quit ScanSnap Home first).");
    Ok(())
}

/// Opens a session; if a remembered address does not answer, searches once and retries.
async fn open_session(cli: &Cli, id: Identity) -> Result<Session, Failure> {
    let (ip, from_memory) = resolve_ip(cli).await?;
    let access = vens_access(cli);
    match Session::open_full(endpoint(cli, ip), id.clone(), None, &trust(cli), &access).await {
        Ok(s) => {
            remember_ip(cli, ip);
            Ok(s)
        }
        Err(e @ (Error::Unreachable(_) | Error::Timeout(_))) if from_memory => {
            let found = discover_supported(cli).await;
            // Nothing new found: the remembered scanner is probably just busy; report that.
            let Some(new_ip) = found.into_iter().find(|f| *f != ip) else {
                return Err(e.into());
            };
            let s =
                Session::open_full(endpoint(cli, new_ip), id, None, &trust(cli), &access).await?;
            remember_ip(cli, new_ip);
            Ok(s)
        }
        Err(e) => Err(e.into()),
    }
}

/// The scanner on USB if there is one that scans, else the one on the network. A problem with the
/// one on USB shows if the network has none either.
async fn connect(cli: &Cli) -> Result<Link, Failure> {
    let port = usb::port(cli.ip.is_none() && !cli.no_usb);
    let problem = match usb::open(port).await {
        Ok(link) => return Ok(link),
        Err(p) if cli.usb => return Err(Failure::Usb(p)),
        Err(p) => p,
    };
    if !problem.is_none() && !cli.identity.exists() {
        return Err(Failure::Usb(problem));
    }
    let id = Identity::load(&cli.identity)?;
    match open_session(cli, id).await {
        Ok(s) => Ok(Link::Net(s)),
        Err(Failure::NotFound) if !problem.is_none() => Err(Failure::Usb(problem)),
        Err(f) => Err(f),
    }
}

/// A name from the scanner fit for the terminal: control and direction characters (escape
/// sequences, line breaks, right-to-left overrides) become `?`; letters such as umlauts stay.
fn printable(s: &str) -> String {
    s.chars()
        .map(|c| {
            let bidi = matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
            if c.is_control() || bidi { '?' } else { c }
        })
        .collect()
}

/// Prints users and the selected user's profiles; marks this PC's entry. Reads only.
async fn run_list(cli: &Cli) -> Result<(), Failure> {
    let id = Identity::load(&cli.identity)?;
    let (ip, _) = resolve_ip(cli).await?;
    refuse_on_ix2500(cli, ip, &id, "the user list").await?;
    let text = lectoscan_net::read_users(endpoint(cli, ip), &id).await?;
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| Failure::Io(format!("list unreadable: {e}")))?;
    let me = id.host_id_hex();
    let selected = v["conn_user"]["select"]["id"].as_str().unwrap_or("");
    println!("Users:");
    for u in v["conn_user"]["users"].as_array().into_iter().flatten() {
        let host = u["host_id"].as_str().unwrap_or("");
        let mut marks = Vec::new();
        if host == selected {
            marks.push("selected");
        }
        if host == me {
            marks.push("this PC");
        }
        let name = printable(u["name"].as_str().unwrap_or("?"));
        if marks.is_empty() {
            println!("  {name}");
        } else {
            println!("  {name} ({})", marks.join(", "));
        }
    }
    let profiles = v["profiles"].as_array().map_or(0, Vec::len);
    println!("Profiles of the selected user: {profiles}");
    for p in v["profiles"].as_array().into_iter().flatten() {
        println!("  {}", printable(p["prof_name"].as_str().unwrap_or("?")));
    }
    Ok(())
}

/// Where owners of other models report what `find --all` prints.
const REPORT_URL: &str = "https://github.com/Ariazonaa/lectoscan/issues/new?template=scanner.yml";

/// Model and dialect of a reply in words, e.g. `ScanSnap iX500 (VENS, 132-byte reply)`.
fn describe(r: &Discovery) -> String {
    let model = r.model.clone().unwrap_or_else(|| "unknown ScanSnap".into());
    let kind = match r.format {
        ReplyFormat::Ssnr => "ssNR".to_owned(),
        ReplyFormat::Vens144 => "VENS, 144-byte reply".to_owned(),
        ReplyFormat::Vens132 => "VENS, 132-byte reply".to_owned(),
        ReplyFormat::V2ss => "V2ss, layout unverified".to_owned(),
        ReplyFormat::Unknown => format!("tag {}, {} bytes", r.tag_text(), r.raw.len()),
    };
    format!("{model} ({kind})")
}

/// What `find` adds after a supported model: whether it is untested, and for the iX2500 whether a
/// computer uses it now.
fn status_note(r: &Discovery) -> String {
    let mut notes = Vec::new();
    if r.known_model().is_some_and(|m| !m.tested) {
        notes.push("supported, not tested on a real device yet");
    }
    match r.occupied() {
        Some(true) => notes.push("in use by a computer"),
        Some(false) => notes.push("free"),
        None => {}
    }
    if notes.is_empty() {
        String::new()
    } else {
        format!(" ({})", notes.join(", "))
    }
}

/// Hex dump, 16 bytes per line with the offset in front.
fn hex_dump(b: &[u8]) -> String {
    b.chunks(16)
        .enumerate()
        .map(|(i, c)| {
            let hex: Vec<String> = c.iter().map(|x| format!("{x:02x}")).collect();
            let text: String = c
                .iter()
                .map(|&x| {
                    if x.is_ascii_graphic() || x == b' ' {
                        char::from(x)
                    } else {
                        '.'
                    }
                })
                .collect();
            format!("    {:04x}  {:<47}  {text}\n", i * 16, hex.join(" "))
        })
        .collect()
}

/// `find --all`: every reply, redacted, and how to report it.
async fn run_find_all(cli: &Cli) -> Result<(), Failure> {
    let replies = lectoscan_net::discover(&discovery_targets(cli), SEARCH_WAIT).await;
    if replies.is_empty() {
        return Err(Failure::NotFound);
    }
    println!("Probes sent: VENS, ssNR, V2ss. Replies: {}", replies.len());
    for (ip, r) in &replies {
        println!();
        println!("{ip}  {}", describe(r));
        let port = |p: Option<u16>| p.map_or("?".to_owned(), |p| p.to_string());
        if r.format != ReplyFormat::Unknown {
            println!(
                "  scan port {}, control port {}",
                port(r.scan_port),
                port(r.control_port)
            );
        }
        if let Some(v) = r.interface_version {
            println!("  interface version {v}");
        }
        if let Some(p) = r.password {
            println!("  password set: {}", if p { "yes" } else { "no" });
        }
        if let Some(o) = r.occupied() {
            println!("  in use by a computer: {}", if o { "yes" } else { "no" });
        }
        let support = match r.known_model() {
            Some(_) if !r.supported() => "not supported yet (the scanner asks for a password)",
            Some(m) if m.tested => "supported",
            Some(_) => "supported, not tested on a real device yet (please report how it works)",
            None => "not supported yet",
        };
        println!("  Lectoscan: {support}");
        println!(
            "  reply ({} bytes; addresses, MAC, host ID and serial number replaced):",
            r.raw.len()
        );
        print!(
            "{}",
            hex_dump(&capture::redact::redact_discovery(&r.raw, *ip))
        );
    }
    println!();
    println!(
        "Another model than the iX1600, iX1500, iX2500 or iX1300? Please report it with the form \"Support my scanner\": {REPORT_URL}"
    );
    println!(
        "Paste everything from \"Probes sent\" on; you may leave out the address at the start of each reply."
    );
    Ok(())
}

async fn run_find(cli: &Cli, all: bool) -> Result<(), Failure> {
    if all {
        return run_find_all(cli).await;
    }
    let plugged = if cli.no_usb || cli.ip.is_some() {
        Vec::new()
    } else {
        usb::plugged_in()
    };
    for m in &plugged {
        println!("USB  {}", m.name);
    }
    if cli.usb {
        return if plugged.is_empty() {
            Err(Failure::Usb(usb::Problem::None))
        } else {
            Ok(())
        };
    }
    let found = discover(cli).await;
    for f in &found {
        if f.supported() {
            println!(
                "{}  {}{}",
                f.ip,
                f.reply.model.as_deref().unwrap_or_default(),
                status_note(&f.reply)
            );
        } else {
            println!("{}  {}: not supported yet", f.ip, describe(&f.reply));
        }
    }
    let Some(first) = found.iter().find(|f| f.supported()) else {
        if !found.is_empty() {
            println!("Details for a report: lectoscan find --all");
        }
        if !plugged.is_empty() {
            return Ok(());
        }
        return Err(Failure::NotFound);
    };
    remember_ip(cli, first.ip);
    Ok(())
}

async fn real_main(cli: &Cli) -> u8 {
    let fail = |f: Failure| {
        eprintln!("Error: {f}");
        let code = f.exit_code();
        if code == 3 && !matches!(f, Failure::Net(Error::NotSelected) | Failure::Usb(_)) {
            eprintln!("Note: is ScanSnap Home running? Then quit it and try again.");
        }
        code
    };
    if let Command::Completions { shell } = cli.command {
        // into memory first: a closed pipe is no reason to crash
        let mut script = Vec::new();
        clap_complete::generate(shell, &mut Cli::command(), "lectoscan", &mut script);
        return match std::io::Write::write_all(&mut std::io::stdout(), &script) {
            Ok(()) => 0,
            Err(_) => 1,
        };
    }
    if let Command::Capture(c) = &cli.command {
        return match run_capture(c) {
            Ok(()) => 0,
            Err(f) => fail(f),
        };
    }
    if cli.usb
        && matches!(
            cli.command,
            Command::Pair | Command::Users | Command::Panel(_)
        )
    {
        return fail(Failure::Io(
            "this works over Wi-Fi only; over USB there is nothing to pair, just scan".into(),
        ));
    }
    if let Command::Find { all } = cli.command {
        return match run_find(cli, all).await {
            Ok(()) => 0,
            Err(f) => fail(f),
        };
    }
    if let Command::Panel(p) = &cli.command {
        let r = match p {
            PanelCommand::Write {
                profiles,
                folders,
                folder_user,
                folder_keep_blank,
                folder_turn,
            } => {
                let look = (!folder_keep_blank, *folder_turn);
                run_panel_write(cli, profiles, folders, folder_user.as_deref(), look).await
            }
            PanelCommand::Current => run_panel_current(cli).await,
        };
        return match r {
            Ok(()) => 0,
            Err(f) => fail(f),
        };
    }
    if matches!(cli.command, Command::Users) {
        return match run_list(cli).await {
            Ok(()) => 0,
            Err(f) => fail(f),
        };
    }
    if matches!(cli.command, Command::Pair) {
        let (ip, from_memory) = match resolve_ip(cli).await {
            Ok(x) => x,
            Err(f) => return fail(f),
        };
        let mac = Identity::load(&cli.identity).map_or([0; 6], |id| id.host_mac);
        let model = lectoscan_net::model_at(endpoint(cli, ip), mac, None).await;
        if let Ok(m) = &model
            && m.api == lectoscan_proto::model::Api::Https
        {
            return match run_pair_ix2500(endpoint(cli, ip), cli).await {
                Ok(()) => 0,
                Err(f) => fail(f),
            };
        }
        if let Ok(m) = &model
            && m.api == lectoscan_proto::model::Api::VensNew
        {
            return match run_pair_ix1300(endpoint(cli, ip), cli).await {
                Ok(()) => 0,
                Err(f) => fail(f),
            };
        }
        if let Ok(m) = &model
            && m.api == lectoscan_proto::model::Api::VensOld
        {
            return match run_pair_ix500(endpoint(cli, ip), cli, m).await {
                Ok(()) => 0,
                Err(f) => fail(f),
            };
        }
        let mut ep = endpoint(cli, ip);
        let (mut result, started) = run_pair(ep, cli).await;
        // A remembered address that never answered (pairing did not start): search once and retry
        // there. Once pairing started, the scanner did answer, so never switch to another one.
        if from_memory
            && !started
            && matches!(
                result,
                Err(Failure::Net(Error::Unreachable(_) | Error::Timeout(_)))
            )
            && let Some(new_ip) = discover_supported(cli).await.into_iter().find(|f| *f != ip)
        {
            ep = endpoint(cli, new_ip);
            result = run_pair(ep, cli).await.0;
        }
        return match result {
            Ok(r) => {
                remember_ip(cli, ep.ip);
                print_pair(&r);
                0
            }
            Err(f) => fail(f),
        };
    }
    let mut session = tokio::select! {
        r = connect(cli) => match r {
            Ok(s) => s,
            Err(f) => return fail(f),
        },
        _ = tokio::signal::ctrl_c() => return 130,
    };
    let result = tokio::select! {
        r = run(&mut session, cli) => Some(r),
        _ = tokio::signal::ctrl_c() => None,
    };
    // Closing is bounded: a second Ctrl+C or 15 s without an answer ends the program anyway.
    let closed = tokio::select! {
        r = tokio::time::timeout(std::time::Duration::from_secs(15), session.close()) => {
            r.unwrap_or(Err(Error::Timeout(Step::CloseSession)))
        }
        _ = tokio::signal::ctrl_c() => {
            eprintln!("Cancelled, session not closed.");
            return 130;
        }
    };
    match result {
        None => {
            eprintln!("Cancelled.");
            130
        }
        Some(Err(f)) => fail(f),
        Some(Ok(())) => closed.map_or_else(|e| fail(e.into()), |()| 0),
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    if double_clicked(std::env::args_os().len(), console_programs()) {
        println!("{NO_APP}");
        let _ = std::io::stdin().read_line(&mut String::new());
        return ExitCode::SUCCESS;
    }
    let cli = Cli::parse();
    ExitCode::from(real_main(&cli).await)
}

/// For people who took this for the app: its window would close before they can read anything.
const NO_APP: &str = "This is Lectoscan's command line tool. It has no window of its own.

You want the app? Get it here: https://lectoscan.com/#download
On Windows that is the file ending in \"-setup.exe\".

Press Enter to close this window.";

/// Whether the tool was opened from the desktop: with nothing to do, in a console window that
/// Windows made for it alone.
fn double_clicked(arguments: usize, programs: Option<u32>) -> bool {
    arguments <= 1 && programs == Some(1)
}

/// How many programs use the console window; `None` without one, and where that says nothing.
fn console_programs() -> Option<u32> {
    #[cfg(windows)]
    {
        let mut ids = [0u32; 2];
        // SAFETY: a buffer with its length; more programs than fit are only counted.
        let n = unsafe {
            windows_sys::Win32::System::Console::GetConsoleProcessList(
                ids.as_mut_ptr(),
                ids.len() as u32,
            )
        };
        (n > 0).then_some(n)
    }
    #[cfg(not(windows))]
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_double_click_gets_the_way_to_the_app() {
        assert!(double_clicked(1, Some(1)));
        // from a shell, with something to do, or from a script without a console
        assert!(!double_clicked(1, Some(2)));
        assert!(!double_clicked(2, Some(1)));
        assert!(!double_clicked(1, None));
        assert!(NO_APP.contains("lectoscan.com/#download"));
    }

    #[test]
    fn names_from_the_scanner_lose_control_characters() {
        assert_eq!(printable("Büro\x1b[2J\r\nX\u{202e}"), "Büro?[2J??X?");
        assert_eq!(printable("PC-A"), "PC-A");
    }

    #[test]
    fn the_older_german_names_still_work() {
        let cli = Cli::try_parse_from(["lectoscan", "scan", "--grau", "--einseitig"]).unwrap();
        let Command::Scan(args) = cli.command else {
            panic!("not scan")
        };
        assert!(args.gray && args.front_only);
        let cli = Cli::try_parse_from(["lectoscan", "liste"]).unwrap();
        assert!(matches!(cli.command, Command::Users));
    }

    #[test]
    fn panel_specs_parse_with_defaults() {
        let p = |s: &str| parse_panel_spec(s);
        assert_eq!(
            p("Dokument"),
            Ok(PanelSpec {
                name: "Dokument".into(),
                dpi: 300,
                color: true,
                duplex: true,
                icon: 7
            })
        );
        assert_eq!(
            p("Grau:200:gray:front"),
            Ok(PanelSpec {
                name: "Grau".into(),
                dpi: 200,
                color: false,
                duplex: false,
                icon: 7
            })
        );
        assert_eq!(p("Beleg:300:color:front:24").map(|s| s.icon), Ok(24));
        assert_eq!(p("A:300:color:both:1").map(|s| s.icon), Ok(1));
        assert_eq!(p("A:300:color:both:30").map(|s| s.icon), Ok(30));
        assert!(p("A:300:color:both:31").is_err());
        for bad in ["0", "100", "x", "", "-1"] {
            assert!(p(&format!("A:300:color:both:{bad}")).is_err(), "{bad:?}");
        }
        assert_eq!(p("Foto:600").map(|s| (s.dpi, s.color)), Ok((600, true)));
        assert!(p("").is_err());
        assert!(p("A:400").is_err());
        assert!(p("A:300:blue").is_err());
        assert!(p("A:300:color:back").is_err());
        assert!(p("A:300:color:both:7:x").is_err());
        let cli = Cli::try_parse_from(["lectoscan", "panel", "write", "A", "B:150"]).unwrap();
        let Command::Panel(PanelCommand::Write { profiles, .. }) = cli.command else {
            panic!("not panel write")
        };
        assert_eq!(profiles.len(), 2);
        assert!(Cli::try_parse_from(["lectoscan", "panel", "write"]).is_err());
    }

    #[test]
    fn panel_profile_ids_first_keeps_the_identity() {
        let id = Identity {
            host_id: [1; 8],
            host_mac: [2; 6],
            host_port: 55265,
            user_id: "u".into(),
            prof_id: "0123456789abcdef0123456789abcdef".into(),
        };
        let spec = |n: &str| parse_panel_spec(n).unwrap();
        let a = panel_profiles(&id, &[spec("A"), spec("B")]).unwrap();
        assert_eq!(a[0].prof_id, id.prof_id);
        assert_eq!(a[1].prof_id, panel_prof_id(&id.prof_id, "cli:B"));
        let again = panel_profiles(&id, &[spec("A"), spec("C"), spec("B")]).unwrap();
        assert_eq!(again[2].prof_id, a[1].prof_id, "same name, same ID");
        assert!(panel_profiles(&id, &[spec("A"), spec("A:150")]).is_err());
        let icons = panel_profiles(&id, &[spec("A"), spec("B:300:color:both:12")]).unwrap();
        assert_eq!((icons[0].icon_id, icons[1].icon_id), (7, 12));
        assert!(icons.iter().all(|p| p.color_id == 2));
    }

    #[test]
    fn gray_pages_name_their_resolution() {
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode_image(&image::RgbImage::from_pixel(
                16,
                16,
                image::Rgb([200, 40, 40]),
            ))
            .unwrap();
        let page = Page {
            side: lectoscan_proto::Side::Front,
            sheet: 1,
            jpeg,
            width: 16,
            height: 16,
        };
        let gray = ScanSettings {
            color: false,
            dpi: 200,
            duplex: true,
            double_feed: true,
        };
        let out = to_gray(gray, vec![page]);
        // JFIF: dots per inch, across and down
        assert_eq!(out[0].jpeg[13..18], [1, 0, 200, 0, 200]);
    }

    #[test]
    fn network_folders_from_the_command_line() {
        let f = parse_folder_spec("NAS:200:gray=//192.0.2.10/scans/post").unwrap();
        assert_eq!(
            (f.server.as_str(), f.path.as_str()),
            ("192.0.2.10", "/scans/post")
        );
        assert_eq!((f.profile.name.as_str(), f.profile.dpi), ("NAS", 200));
        for bad in ["NAS", "=//nas/scans", "NAS=nas/scans", "NAS=//nas"] {
            assert!(parse_folder_spec(bad).is_err(), "{bad}");
        }
        let id = Identity {
            host_id: [1; 8],
            host_mac: [2; 6],
            host_port: 55265,
            user_id: "u".into(),
            prof_id: "0123456789abcdef0123456789abcdef".into(),
        };
        let mut all = panel_profiles(&id, &[parse_panel_spec("A").unwrap()]).unwrap();
        let fs = [f];
        add_folders(&id, &mut all, &fs, ("u", "p"), (true, false)).unwrap();
        assert_eq!(all[0].folder, None);
        assert!(all[1].folder.is_some() && all[1].prof_id != id.prof_id);
        assert!(add_folders(&id, &mut all, &fs, ("u", "p"), (true, false)).is_err());
        // a user or a switch without a folder is a mistake
        let line = ["lectoscan", "panel", "write", "A", "--folder-user", "x"];
        assert!(Cli::try_parse_from(line).is_err());
    }

    #[test]
    fn unique_file_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("lectoscan-unique-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = create_unique(&dir, "backup-users-x", "json", b"one").unwrap();
        let b = create_unique(&dir, "backup-users-x", "json", b"two").unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read(&a).unwrap(), b"one");
        assert_eq!(std::fs::read(&b).unwrap(), b"two");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_write_leaves_no_half_file() {
        let dir = std::env::temp_dir().join(format!("lectoscan-half-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let r = create_unique_with(&dir, "scan", "jpg", |f| {
            std::io::Write::write_all(f, b"half")?;
            Err(std::io::Error::other("disk full"))
        });
        assert!(r.is_err());
        assert!(!dir.join("scan.jpg").exists(), "partial file removed");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
