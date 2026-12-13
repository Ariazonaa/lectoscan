//! `onyxscan`: scan with the ScanSnap iX1600 over Wi-Fi.

use std::fmt;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use onyxscan_net::{
    DEFAULT_POLL, Endpoint, Error, Identity, Page, PairReport, ScanSettings, Session, Trigger,
    pair, wait_for_button,
};
use onyxscan_proto::scsi::Side;

#[derive(Parser)]
#[command(
    name = "onyxscan",
    version,
    about = "ScanSnap iX1600 über WLAN bedienen"
)]
struct Cli {
    /// IPv4-Adresse des Scanners (sonst die gemerkte Adresse oder die Suche im Netz)
    #[arg(long)]
    ip: Option<Ipv4Addr>,
    /// Datei mit der eigenen Onyxscan-Kennung (`pair` legt sie an, falls sie fehlt)
    #[arg(long, default_value = "captures/onyxscan-identity.json")]
    identity: PathBuf,
    /// Zielordner für die JPEG-Dateien
    #[arg(long, default_value = "captures/cli")]
    out: PathBuf,
    #[arg(long, default_value_t = 53219, hide = true)]
    control_port: u16,
    #[arg(long, default_value_t = 53218, hide = true)]
    scan_port: u16,
    #[arg(long, default_value_t = 52217, hide = true)]
    discovery_port: u16,
    #[command(subcommand)]
    command: Command,
}

fn parse_dpi(s: &str) -> Result<u16, String> {
    match s {
        "150" => Ok(150),
        "300" => Ok(300),
        "600" => Ok(600),
        _ => Err("erlaubt sind 150, 300 oder 600".into()),
    }
}

#[derive(clap::Args, Clone, Copy)]
struct ScanArgs {
    /// In Graustufen speichern (Standard: Farbe; der Scanner liefert Farbe, der PC wandelt um)
    #[arg(long)]
    grau: bool,
    /// Auflösung in dpi
    #[arg(long, default_value_t = 300, value_parser = parse_dpi)]
    dpi: u16,
    /// Nur die Vorderseite behalten
    #[arg(long)]
    einseitig: bool,
}

impl ScanArgs {
    fn settings(self) -> ScanSettings {
        ScanSettings {
            color: !self.grau,
            dpi: self.dpi,
            duplex: !self.einseitig,
        }
    }
}

#[derive(Subcommand)]
enum Command {
    /// Einmal vom PC aus scannen (Standard: Farbe, 300 dpi, beidseitig)
    Scan(ScanArgs),
    /// Auf die Scan-Taste am Gerät warten und jeweils scannen, bis Strg+C
    Listen(ScanArgs),
    /// Papier und Tastenanforderung anzeigen
    Status,
    /// Onyxscan als eigenen Benutzer am Scanner anlegen (erzeugt die Kennung, falls sie fehlt)
    Pair,
    /// Scanner im Netz suchen und auflisten
    Find,
    /// Benutzer und Profile am Scanner anzeigen (nur lesen)
    Liste,
}

enum Failure {
    Net(Error),
    Io(String),
    NotFound,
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
            Failure::NotFound => f.write_str(
                "Scanner nicht gefunden: eingeschaltet und im selben Netz? Sonst mit --ip angeben",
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
            Failure::NotFound => 3,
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
    let io = |e: std::io::Error| Failure::Io(format!("Dateifehler: {e}"));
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
            "Blatt {} {}: {} ({}x{}, {} KB)",
            p.sheet,
            if p.side == Side::Front {
                "vorn"
            } else {
                "hinten"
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
    println!("Fertig: {pages} Seiten gespeichert.");
}

fn warn_untested(settings: ScanSettings) {
    if !settings.is_verified() {
        eprintln!(
            "Hinweis: Diese Einstellung ist am iX1600 ungetestet (geprüft sind 150, 300 und 600 dpi)."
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
        match onyxscan_doc::page::gray_jpeg(&p.jpeg) {
            Ok(jpeg) => p.jpeg = jpeg,
            Err(e) => eprintln!("Blatt {}: bleibt in Farbe ({e})", p.sheet),
        }
    }
    pages
}

async fn run(s: &mut Session, cli: &Cli) -> Result<(), Failure> {
    match cli.command {
        Command::Scan(args) => {
            let settings = args.settings();
            warn_untested(settings);
            match s.scan(settings, Trigger::Pc).await {
                Ok(pages) => summary(save(&cli.out, &to_gray(settings, pages))?),
                Err(Error::Partial { pages, cause }) => {
                    let n = save(&cli.out, &to_gray(settings, pages))?;
                    println!("{n} Seiten vor dem Abbruch gespeichert.");
                    return Err(Failure::Net(*cause));
                }
                Err(e) => return Err(e.into()),
            }
        }
        Command::Listen(args) => {
            let settings = args.settings();
            warn_untested(settings);
            println!("Warte auf die Scan-Taste (Strg+C beendet) ...");
            let mut total = 0;
            loop {
                wait_for_button(s, DEFAULT_POLL).await?;
                match s.scan(settings, Trigger::Button).await {
                    Ok(pages) => total += save(&cli.out, &to_gray(settings, pages))?,
                    Err(Error::FeederEmpty) => println!("Kein Papier im Einzug."),
                    Err(Error::Partial { pages, cause }) => {
                        total += save(&cli.out, &to_gray(settings, pages))?;
                        eprintln!("Fehler: {cause}");
                    }
                    // e.g. a jam on the first sheet: report it and keep waiting, like a partial batch
                    Err(e @ Error::Scanner(_)) => eprintln!("Fehler: {e}"),
                    Err(e) => return Err(e.into()),
                }
                println!("Insgesamt {total} Seiten. Warte auf die Scan-Taste ...");
            }
        }
        Command::Pair | Command::Find | Command::Liste => {
            unreachable!("handled before the session opens")
        }
        Command::Status => {
            let st = s.status().await?;
            let yn = |b: bool| if b { "ja" } else { "nein" };
            println!("Papier im Einzug: {}", yn(st.paper_loaded()));
            println!("Tastendruck angefordert: {}", yn(st.button_requested()));
        }
    }
    Ok(())
}

/// Loads the identity, or creates and saves a new one if the file does not exist.
fn own_identity(cli: &Cli, scanner_ip: Ipv4Addr) -> Result<Identity, Failure> {
    if cli.identity.exists() {
        return Ok(Identity::load(&cli.identity)?);
    }
    let mac =
        onyxscan_net::host::adapter_mac(scanner_ip).unwrap_or_else(onyxscan_net::host::random_mac);
    let id = Identity::generate(mac);
    if let Some(dir) = cli.identity.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| Failure::Io(format!("Dateifehler: {e}")))?;
    }
    id.save_new(&cli.identity)?;
    println!("Neue Kennung angelegt: {}", cli.identity.display());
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
    Err(std::io::Error::other("zu viele gleichnamige Dateien"))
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

/// Runs pairing; the flag says whether pairing got as far as the backup (and so may have touched
/// the scanner). Only when it did not is a retry at another address safe.
async fn run_pair(ep: Endpoint, cli: &Cli) -> (Result<PairReport, Failure>, bool) {
    let id = match own_identity(cli, ep.ip) {
        Ok(id) => id,
        Err(f) => return (Err(f), false),
    };
    let mut backup = None;
    let report = {
        let fut = pair(ep, &id, |json| {
            backup = Some(save_backup(&cli.out, json)?);
            Ok(())
        });
        tokio::pin!(fut);
        // Ctrl+C must not cut pairing short: the scanner would stay on "Wird verarbeitet".
        loop {
            tokio::select! {
                r = &mut fut => break r,
                _ = tokio::signal::ctrl_c() => {
                    eprintln!("Bitte warten: die Kopplung wird sauber beendet ...");
                }
            }
        }
    };
    if let Some(path) = &backup {
        println!("Sicherung der Benutzerliste: {}", path.display());
    }
    (report.map_err(Failure::from), backup.is_some())
}

fn print_pair(r: &PairReport) {
    println!(
        "Gekoppelt: {} Benutzer, {} Profile beim gewählten Benutzer.",
        r.users, r.profiles
    );
    if !r.read_back {
        println!(
            "Hinweis: Die Liste wurde geschrieben, ließ sich danach aber nicht nachlesen; die Zahlen stammen aus der geschriebenen Liste."
        );
    }
    if r.profile_written {
        println!(
            "Profil „Onyxscan“ geschrieben. Fertig: `onyxscan scan` und `onyxscan listen` funktionieren jetzt."
        );
    } else {
        println!(
            "Nächster Schritt: Am Display oben auf den Benutzernamen tippen, „Onyxscan“ wählen, dann `onyxscan pair` noch einmal ausführen."
        );
    }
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

async fn discover(cli: &Cli) -> Vec<(Ipv4Addr, onyxscan_proto::probe::ProbeReply)> {
    let targets = onyxscan_net::host::discovery_targets(cli.discovery_port);
    onyxscan_net::find_scanners(&targets, std::time::Duration::from_secs(2)).await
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
    discover(cli)
        .await
        .first()
        .map(|(ip, _)| (*ip, false))
        .ok_or(Failure::NotFound)
}

fn endpoint(cli: &Cli, ip: Ipv4Addr) -> Endpoint {
    Endpoint {
        ip,
        control_port: cli.control_port,
        scan_port: cli.scan_port,
        discovery_port: cli.discovery_port,
    }
}

/// Opens a session; if a remembered address does not answer, searches once and retries.
async fn open_session(cli: &Cli, id: Identity) -> Result<Session, Failure> {
    let (ip, from_memory) = resolve_ip(cli).await?;
    match Session::open(endpoint(cli, ip), id.clone()).await {
        Ok(s) => {
            remember_ip(cli, ip);
            Ok(s)
        }
        Err(e @ (Error::Unreachable(_) | Error::Timeout(_))) if from_memory => {
            let found = discover(cli).await;
            // Nothing new found: the remembered scanner is probably just busy; report that.
            let Some((new_ip, _)) = found.into_iter().find(|(f, _)| *f != ip) else {
                return Err(e.into());
            };
            let s = Session::open(endpoint(cli, new_ip), id).await?;
            remember_ip(cli, new_ip);
            Ok(s)
        }
        Err(e) => Err(e.into()),
    }
}

/// Prints users and the selected user's profiles; marks this PC's entry. Reads only.
async fn run_list(cli: &Cli) -> Result<(), Failure> {
    let id = Identity::load(&cli.identity)?;
    let (ip, _) = resolve_ip(cli).await?;
    let text = onyxscan_net::read_users(endpoint(cli, ip), &id).await?;
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| Failure::Io(format!("Liste unlesbar: {e}")))?;
    let me = id.host_id_hex();
    let selected = v["conn_user"]["select"]["id"].as_str().unwrap_or("");
    println!("Benutzer:");
    for u in v["conn_user"]["users"].as_array().into_iter().flatten() {
        let host = u["host_id"].as_str().unwrap_or("");
        let mut marks = Vec::new();
        if host == selected {
            marks.push("gewählt");
        }
        if host == me {
            marks.push("dieser PC");
        }
        let name = u["name"].as_str().unwrap_or("?");
        if marks.is_empty() {
            println!("  {name}");
        } else {
            println!("  {name} ({})", marks.join(", "));
        }
    }
    let profiles = v["profiles"].as_array().map_or(0, Vec::len);
    println!("Profile des gewählten Benutzers: {profiles}");
    for p in v["profiles"].as_array().into_iter().flatten() {
        println!("  {}", p["prof_name"].as_str().unwrap_or("?"));
    }
    Ok(())
}

async fn run_find(cli: &Cli) -> Result<(), Failure> {
    let found = discover(cli).await;
    if found.is_empty() {
        return Err(Failure::NotFound);
    }
    for (ip, r) in &found {
        println!("{ip}  {}", r.model);
    }
    remember_ip(cli, found[0].0);
    Ok(())
}

async fn real_main(cli: &Cli) -> u8 {
    let fail = |f: Failure| {
        eprintln!("Fehler: {f}");
        let code = f.exit_code();
        if code == 3 && !matches!(f, Failure::Net(Error::NotSelected)) {
            eprintln!("Hinweis: Läuft ScanSnap Home? Dann beenden und erneut versuchen.");
        }
        code
    };
    if matches!(cli.command, Command::Find) {
        return match run_find(cli).await {
            Ok(()) => 0,
            Err(f) => fail(f),
        };
    }
    if matches!(cli.command, Command::Liste) {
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
            && let Some((new_ip, _)) = discover(cli).await.into_iter().find(|(f, _)| *f != ip)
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
    let id = match Identity::load(&cli.identity) {
        Ok(id) => id,
        Err(e) => return fail(e.into()),
    };
    let mut session = tokio::select! {
        r = open_session(cli, id) => match r {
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
            r.unwrap_or(Err(Error::Timeout("Schließen der Scan-Sitzung")))
        }
        _ = tokio::signal::ctrl_c() => {
            eprintln!("Abgebrochen, Sitzung nicht geschlossen.");
            return 130;
        }
    };
    match result {
        None => {
            eprintln!("Abgebrochen.");
            130
        }
        Some(Err(f)) => fail(f),
        Some(Ok(())) => closed.map_or_else(|e| fail(e.into()), |()| 0),
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    ExitCode::from(real_main(&cli).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_file_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("onyxscan-unique-{}", std::process::id()));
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
        let dir = std::env::temp_dir().join(format!("onyxscan-half-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let r = create_unique_with(&dir, "scan", "jpg", |f| {
            std::io::Write::write_all(f, b"half")?;
            Err(std::io::Error::other("Platte voll"))
        });
        assert!(r.is_err());
        assert!(!dir.join("scan.jpg").exists(), "partial file removed");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
