//! What happened, for bug reports: a small log and the diagnostics file.
//!
//! The important events (start, connection changes, scans, saving, updates, text recognition
//! failures, panics) go into a ring buffer in memory and into `<app folder>/logs/lectoscan.log`,
//! which is kept below [`FILE_LIMIT`] by moving it to `lectoscan.log.1` (one older file).
//!
//! Every message is redacted when it is written, so neither the file nor the diagnostics hold
//! private data: IP and MAC addresses, scanner, host, user and profile IDs, serial numbers, user
//! and computer names and paths are replaced by placeholders (`<ip-1>`, `<mac-1>`, `<id-1>`,
//! `<serial-1>`, `<user>`, `<pc>`, `<folder>`). The same value gets the same placeholder for as
//! long as the log runs, so a reader can still tell that two lines mean the same address. Values
//! known to the app (the identity's IDs, the folders in the settings, the user name) are
//! registered with [`Log::protect`]; patterns catch the rest. Callers name folders by their last
//! part only ([`folder_name`]) and never log file names of scans.
//!
//! The log and the diagnostics are for the maintainers: plain English, like the library crates.

use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Largest size of `lectoscan.log` before it moves to `lectoscan.log.1`.
pub const FILE_LIMIT: u64 = 256 * 1024;
/// Lines kept in memory.
const RING: usize = 1000;
/// Most log text a diagnostics file carries (the newest part).
const REPORT_LOG_LIMIT: usize = 2 * FILE_LIMIT as usize;

/// What a protected value is, for its placeholder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Secret {
    /// `<ip-N>`
    Ip,
    /// `<mac-N>`
    Mac,
    /// `<id-N>`: scanner, host, user and profile IDs.
    Id,
    /// `<serial-N>`
    Serial,
    /// `<user>`: the user's name (matched as a whole word).
    User,
    /// `<pc>`: the computer's name (matched as a whole word).
    Pc,
    /// `<folder>`: a path.
    Folder,
    /// A recipient configured in a scan profile.
    Email,
}

impl Secret {
    fn label(self) -> &'static str {
        match self {
            Secret::Ip => "ip",
            Secret::Mac => "mac",
            Secret::Id => "id",
            Secret::Serial => "serial",
            Secret::User => "user",
            Secret::Pc => "pc",
            Secret::Folder => "folder",
            Secret::Email => "email",
        }
    }

    /// Numbered placeholders tell values apart; names and folders need not.
    fn numbered(self) -> bool {
        matches!(self, Secret::Ip | Secret::Mac | Secret::Id | Secret::Serial)
    }

    /// Matched only where no letter or digit touches it on either side.
    fn whole_word(self) -> bool {
        matches!(self, Secret::User | Secret::Pc)
    }
}

/// Replaces private values in text by placeholders, the same value always by the same one.
#[derive(Debug, Default)]
pub struct Redactor {
    /// Registered values (ASCII lower case) and their kind, longest first.
    known: Vec<(String, Secret)>,
    /// Placeholders handed out, by kind and value (ASCII lower case).
    given: HashMap<(Secret, String), String>,
    counts: HashMap<Secret, usize>,
}

/// Shortest value [`Redactor::protect`] takes: shorter ones would hit ordinary words.
const MIN_SECRET: usize = 3;

impl Redactor {
    /// A redactor that knows no values yet (the patterns work anyway).
    pub fn new() -> Redactor {
        Redactor::default()
    }

    /// Registers a value to replace wherever it appears (case does not matter for ASCII).
    pub fn protect(&mut self, kind: Secret, value: &str) {
        let value = value.trim();
        if value.chars().count() < MIN_SECRET {
            return;
        }
        let lower = value.to_ascii_lowercase();
        if self.known.iter().any(|(v, k)| *v == lower && *k == kind) {
            return;
        }
        self.known.push((lower, kind));
        self.known.sort_by_key(|k| std::cmp::Reverse(k.0.len()));
    }

    /// Registers a folder and, on Windows, its form with the other separator.
    pub fn protect_path(&mut self, path: &Path) {
        let text = path.display().to_string();
        let text = text.trim_end_matches(['\\', '/']);
        // a drive or the root alone is no secret, and would swallow every path
        if text.chars().filter(|c| c.is_alphanumeric()).count() < MIN_SECRET || is_drive_root(text)
        {
            return;
        }
        self.protect(Secret::Folder, text);
        if text.contains('\\') {
            self.protect(Secret::Folder, &text.replace('\\', "/"));
        }
    }

    fn placeholder(&mut self, kind: Secret, value: &str) -> String {
        if !kind.numbered() {
            return format!("<{}>", kind.label());
        }
        let mut value = value.to_ascii_lowercase();
        if kind == Secret::Mac {
            // one placeholder for every spelling of an address
            value.retain(|c| c.is_ascii_hexdigit());
        }
        let key = (kind, value);
        if let Some(p) = self.given.get(&key) {
            return p.clone();
        }
        let n = self.counts.entry(kind).or_insert(0);
        *n += 1;
        let p = format!("<{}-{}>", kind.label(), n);
        self.given.insert(key, p.clone());
        p
    }

    /// `text` with every private value replaced.
    pub fn redact(&mut self, text: &str) -> String {
        let mut out = text.to_owned();
        // registered values first: they find paths with spaces; whole folders before the
        // names inside them
        let known = self.known.clone();
        for (value, kind) in known.iter().filter(|(_, k)| *k == Secret::Folder) {
            out = self.replace_known(&out, value, *kind);
        }
        for (value, kind) in known.iter().filter(|(_, k)| *k != Secret::Folder) {
            out = self.replace_known(&out, value, *kind);
        }
        out = redact_paths(&out);
        out = self.replace_runs(&out, is_uuid_char, |run| uuid(run).then_some(Secret::Id));
        out = self.replace_runs(&out, is_mac_char, |run| mac(run).then_some(Secret::Mac));
        out = self.replace_runs(&out, is_ipv6_char, |run| ipv6(run).then_some(Secret::Ip));
        out = self.replace_runs(&out, is_ipv4_char, |run| ipv4(run).then_some(Secret::Ip));
        out = self.replace_runs(&out, |c| c.is_ascii_alphanumeric(), long_id);
        out
    }

    /// Replaces each appearance of the registered `value` (ASCII lower case) in `text`.
    fn replace_known(&mut self, text: &str, value: &str, kind: Secret) -> String {
        // ASCII lower case keeps every byte offset
        let lower = text.to_ascii_lowercase();
        let mut out = String::with_capacity(text.len());
        let mut from = 0;
        let mut search = 0;
        while let Some(i) = lower[search..].find(value) {
            let at = search + i;
            let end = at + value.len();
            let touches = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
            if kind.whole_word()
                && (touches(text[..at].chars().next_back()) || touches(text[end..].chars().next()))
            {
                search = at + value.chars().next().map_or(1, char::len_utf8);
                continue;
            }
            out.push_str(&text[from..at]);
            out.push_str(&self.placeholder(kind, &text[at..end]));
            from = end;
            search = end;
        }
        out.push_str(&text[from..]);
        out
    }

    /// Replaces maximal runs of `part` characters for which `what` names a kind.
    fn replace_runs(
        &mut self,
        text: &str,
        part: impl Fn(char) -> bool,
        what: impl Fn(&str) -> Option<Secret>,
    ) -> String {
        let mut out = String::with_capacity(text.len());
        let mut run_start: Option<usize> = None;
        // placeholders never match a pattern: too short, no dots or colons
        let flush = |out: &mut String, run: &str, me: &mut Redactor| match what(run) {
            Some(kind) => out.push_str(&me.placeholder(kind, run)),
            None => out.push_str(run),
        };
        for (i, c) in text.char_indices() {
            if part(c) {
                run_start.get_or_insert(i);
            } else {
                if let Some(s) = run_start.take() {
                    flush(&mut out, &text[s..i], self);
                }
                out.push(c);
            }
        }
        if let Some(s) = run_start {
            flush(&mut out, &text[s..], self);
        }
        out
    }
}

fn is_drive_root(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() <= 3 && b.first().is_some_and(u8::is_ascii_alphabetic) && b.get(1) == Some(&b':')
}

fn is_uuid_char(c: char) -> bool {
    c.is_ascii_hexdigit() || c == '-'
}

fn is_mac_char(c: char) -> bool {
    c.is_ascii_hexdigit() || c == ':' || c == '-'
}

fn is_ipv6_char(c: char) -> bool {
    c.is_ascii_hexdigit() || c == ':'
}

fn is_ipv4_char(c: char) -> bool {
    c.is_ascii_digit() || c == '.'
}

/// `8-4-4-4-12` hex digits.
fn uuid(run: &str) -> bool {
    let parts: Vec<&str> = run.split('-').collect();
    parts.len() == 5
        && parts
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(p, n)| p.len() == n && p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Six pairs of hex digits with `:` or `-` between them.
fn mac(run: &str) -> bool {
    [':', '-'].iter().any(|&sep| {
        let parts: Vec<&str> = run.split(sep).collect();
        parts.len() == 6
            && parts
                .iter()
                .all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()))
    })
}

/// An IPv6 address: hex groups with `::` or seven colons. Times (`12:30:45`) are neither.
fn ipv6(run: &str) -> bool {
    let colons = run.matches(':').count();
    let groups_ok = run
        .split(':')
        .all(|g| g.len() <= 4 && g.chars().all(|c| c.is_ascii_hexdigit()));
    groups_ok && (colons == 7 || (run.contains("::") && colons >= 2 && run.len() >= 3))
}

/// Four numbers up to 255 with dots between them, except loopback and the unspecified address.
fn ipv4(run: &str) -> bool {
    let run = run.trim_matches('.');
    let parts: Vec<&str> = run.split('.').collect();
    if parts.len() != 4 {
        return false;
    }
    let mut nums = [0u8; 4];
    for (n, p) in nums.iter_mut().zip(&parts) {
        match p.parse::<u8>() {
            Ok(v) if !p.is_empty() && p.len() <= 3 => *n = v,
            _ => return false,
        }
    }
    !(nums[0] == 127 || nums == [0; 4])
}

/// Long IDs (12 or more hex digits with a digit among them, or 16 or more letters and digits
/// mixed) and serial numbers (8 to 20 upper-case letters and digits, both at least twice).
fn long_id(run: &str) -> Option<Secret> {
    let digits = run.chars().filter(char::is_ascii_digit).count();
    let letters = run.chars().filter(char::is_ascii_alphabetic).count();
    if run.len() >= 12 && digits > 0 && run.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(Secret::Id);
    }
    if run.len() >= 16 && digits > 0 && letters > 0 {
        return Some(Secret::Id);
    }
    let upper = run
        .chars()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    if (8..=20).contains(&run.len()) && upper && digits >= 2 && letters >= 2 {
        return Some(Secret::Serial);
    }
    None
}

/// Characters around a path that are not part of it.
const PATH_EDGE: &[char] = &['"', '\'', '(', ')', '[', ']', ',', ';', '`', '='];

/// Whether `token` starts a path: a drive (`C:\`, `C:/`), a share (`\\`), a Unix path (`/x`,
/// `~/`), or a folder placeholder followed by more path.
fn path_start(token: &str) -> bool {
    let b = token.as_bytes();
    let drive = b.len() >= 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b[2] == b'\\' || b[2] == b'/');
    let unix =
        b.len() >= 2 && b[0] == b'/' && (b[1].is_ascii_alphanumeric() || b"._~".contains(&b[1]));
    drive
        || token.starts_with("\\\\")
        || unix
        || token.starts_with("~/")
        || token.starts_with("<folder>\\")
        || token.starts_with("<folder>/")
}

/// Replaces paths in `text` by `<folder>`. A path ends at white space, so the next word of a path
/// with spaces is swallowed too when it still holds a separator.
fn redact_paths(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut after_path = false;
    let mut rest = text;
    while !rest.is_empty() {
        let space_end = rest
            .find(|c: char| !c.is_whitespace())
            .unwrap_or(rest.len());
        out.push_str(&rest[..space_end]);
        rest = &rest[space_end..];
        if rest.is_empty() {
            break;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let token = &rest[..end];
        rest = &rest[end..];
        let lead = token.len() - token.trim_start_matches(PATH_EDGE).len();
        let body = &token[lead..];
        let is_path = path_start(body) || body.contains('\\') || (after_path && body.contains('/'));
        if !is_path {
            out.push_str(token);
            after_path = false;
            continue;
        }
        let trail = body.len()
            - body
                .trim_end_matches(PATH_EDGE)
                .trim_end_matches(['.', ':'])
                .len();
        let core_end = body.len() - trail;
        out.push_str(&token[..lead]);
        // a word right after a path is already covered by its placeholder
        if !after_path {
            out.push_str("<folder>");
        }
        out.push_str(&body[core_end..]);
        after_path = true;
    }
    out
}

/// The last part of a folder, the most a log line names of it (`<folder>` for a drive or root).
pub fn folder_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "<folder>".to_owned())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Info,
    Warn,
    Error,
}

impl Level {
    fn label(self) -> &'static str {
        match self {
            Level::Info => "INFO ",
            Level::Warn => "WARN ",
            Level::Error => "ERROR",
        }
    }

    /// The sd-daemon(3) priority prefix the systemd journal reads from a service's output.
    fn journal_prefix(self) -> &'static str {
        match self {
            Level::Info => "<6>",
            Level::Warn => "<4>",
            Level::Error => "<3>",
        }
    }
}

/// Where a mirrored log writes its lines as well (see [`Log::mirror`]).
struct Mirror {
    sink: Box<dyn std::io::Write + Send>,
    /// Each line starts with its journal priority.
    journal: bool,
}

struct Inner {
    redactor: Redactor,
    lines: VecDeque<String>,
    /// Folder of `lectoscan.log`; `None` keeps the log in memory only.
    dir: Option<PathBuf>,
    limit: u64,
    mirror: Option<Mirror>,
}

/// The app's log: redacted lines in memory and in `logs/lectoscan.log`. Share it as `Arc<Log>`.
pub struct Log {
    inner: Mutex<Inner>,
}

/// The log file's name in its folder.
pub const FILE_NAME: &str = "lectoscan.log";
/// The older file's name.
pub const OLD_FILE_NAME: &str = "lectoscan.log.1";

impl Log {
    /// A log writing into `dir` (created when the first line is written) with [`FILE_LIMIT`].
    pub fn new(dir: PathBuf) -> Log {
        Log::with_limit(Some(dir), FILE_LIMIT)
    }

    /// A log kept in memory only.
    pub fn in_memory() -> Log {
        Log::with_limit(None, FILE_LIMIT)
    }

    /// A log with another file size limit (tests).
    pub fn with_limit(dir: Option<PathBuf>, limit: u64) -> Log {
        let mut redactor = Redactor::new();
        protect_environment(&mut redactor);
        Log {
            inner: Mutex::new(Inner {
                redactor,
                lines: VecDeque::new(),
                dir,
                limit,
                mirror: None,
            }),
        }
    }

    /// Writes every line from now on to `sink` as well, redacted like the file (the headless
    /// service passes its standard output, which systemd's journal or `docker logs` collect).
    /// With `journal` each line starts with its sd-daemon(3) priority (`<6>` info, `<4>` warning,
    /// `<3>` error), which the journal turns into the entry's level. A failed write only loses the
    /// mirrored copy.
    pub fn mirror(&self, sink: Box<dyn std::io::Write + Send>, journal: bool) {
        self.lock().mirror = Some(Mirror { sink, journal });
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Registers a value never to be written (see [`Redactor::protect`]).
    pub fn protect(&self, kind: Secret, value: &str) {
        self.lock().redactor.protect(kind, value);
    }

    /// `value` may be written again: it turned out to say nothing about anybody.
    pub fn allow(&self, value: &str) {
        let value = value.trim().to_ascii_lowercase();
        self.lock().redactor.known.retain(|(v, _)| *v != value);
    }

    /// Registers a folder never to be written.
    pub fn protect_path(&self, path: &Path) {
        self.lock().redactor.protect_path(path);
    }

    /// Registers every text value of an identity file (IDs, MAC; the call names stay).
    pub fn protect_identity(&self, json: &str) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
            return;
        };
        let mut inner = self.lock();
        protect_values(&mut inner.redactor, None, &v);
    }

    /// `text` redacted as a log line would be.
    pub fn redact(&self, text: &str) -> String {
        self.lock().redactor.redact(text)
    }

    /// Writes an event.
    pub fn info(&self, message: impl AsRef<str>) {
        self.write(Level::Info, message.as_ref());
    }

    /// Writes something that went wrong but was handled.
    pub fn warn(&self, message: impl AsRef<str>) {
        self.write(Level::Warn, message.as_ref());
    }

    /// Writes an error.
    pub fn error(&self, message: impl AsRef<str>) {
        self.write(Level::Error, message.as_ref());
    }

    fn write(&self, level: Level, message: &str) {
        let mut inner = self.lock();
        // one line per event
        let flat = message.replace("\r\n", " | ").replace(['\n', '\r'], " | ");
        let text = inner.redactor.redact(&flat);
        let line = format!("{} {} {}", stamp(), level.label(), text);
        if inner.lines.len() >= RING {
            inner.lines.pop_front();
        }
        inner.lines.push_back(line.clone());
        if let Some(m) = inner.mirror.as_mut() {
            let prefix = if m.journal {
                level.journal_prefix()
            } else {
                ""
            };
            let text = format!("{prefix}{line}\n");
            let _ = std::io::Write::write_all(&mut m.sink, text.as_bytes())
                .and_then(|()| std::io::Write::flush(&mut m.sink));
        }
        if let Some(dir) = inner.dir.clone() {
            // the log must never stop the app: a failure only loses the file copy
            let _ = append(&dir, &line, inner.limit);
        }
    }

    /// The lines of this run kept in memory, oldest first.
    pub fn lines(&self) -> Vec<String> {
        self.lock().lines.iter().cloned().collect()
    }

    /// The log for the diagnostics: the older file and the current one (also earlier runs), or
    /// the lines in memory when there is no file. At most the newest [`REPORT_LOG_LIMIT`] bytes.
    pub fn text(&self) -> String {
        let inner = self.lock();
        let from_files = inner.dir.as_ref().map(|dir| {
            let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
            read(OLD_FILE_NAME) + &read(FILE_NAME)
        });
        let text = match from_files {
            Some(t) if !t.trim().is_empty() => t,
            _ => {
                let mut t = inner.lines.iter().cloned().collect::<Vec<_>>().join("\n");
                t.push('\n');
                t
            }
        };
        if text.len() <= REPORT_LOG_LIMIT {
            return text;
        }
        let mut cut = text.len() - REPORT_LOG_LIMIT;
        while !text.is_char_boundary(cut) {
            cut += 1;
        }
        // start at a whole line
        let start = text[cut..].find('\n').map_or(cut, |i| cut + i + 1);
        text[start..].to_owned()
    }
}

/// Registers the IDs, addresses and names of an identity file (keys holding `id`, `mac`,
/// `address` or `name`); call names and version texts are no secrets and would hit ordinary
/// words.
fn protect_values(r: &mut Redactor, key: Option<&str>, v: &serde_json::Value) {
    match v {
        serde_json::Value::String(s) => {
            let Some(key) = key.map(str::to_ascii_lowercase) else {
                return;
            };
            if key.contains("mac") {
                r.protect(Secret::Mac, s);
            } else if ["id", "address", "name"].iter().any(|k| key.contains(k)) {
                r.protect(Secret::Id, s);
            }
        }
        serde_json::Value::Array(list) => {
            for item in list {
                protect_values(r, key, item);
            }
        }
        serde_json::Value::Object(map) => {
            for (k, item) in map {
                protect_values(r, Some(k), item);
            }
        }
        _ => {}
    }
}

/// Whether `name` (from the environment or the home folder's name) is worth blanking as the
/// user's name. Short names and words that are path parts in their own right (`/home`, `/root`,
/// the Windows users folder, CI homes) are not: blanking "home" everywhere would break the path
/// redaction.
fn worth_protecting_as_user(name: &str) -> bool {
    const PATH_WORDS: [&str; 6] = ["home", "root", "users", "user", "runner", "github"];
    name.chars().count() >= 2 && !PATH_WORDS.contains(&name.to_ascii_lowercase().as_str())
}

/// The user's and the computer's names and the home folder.
fn protect_environment(r: &mut Redactor) {
    for var in ["USERNAME", "USER", "LOGNAME"] {
        if let Some(name) = std::env::var_os(var) {
            let name = name.to_string_lossy();
            if worth_protecting_as_user(&name) {
                r.protect(Secret::User, &name);
            }
        }
    }
    for var in ["COMPUTERNAME", "HOSTNAME"] {
        if let Some(name) = std::env::var_os(var) {
            r.protect(Secret::Pc, &name.to_string_lossy());
        }
    }
    if let Some(home) = dirs::home_dir() {
        if let Some(name) = home.file_name()
            && worth_protecting_as_user(&name.to_string_lossy())
        {
            r.protect(Secret::User, &name.to_string_lossy());
        }
        r.protect_path(&home);
    }
}

/// Appends `line` to the log file in `dir`; past `limit` the file moves to the older one first.
fn append(dir: &Path, line: &str, limit: u64) -> std::io::Result<()> {
    use std::io::Write as _;
    std::fs::create_dir_all(dir)?;
    let file = dir.join(FILE_NAME);
    let size = std::fs::metadata(&file).map_or(0, |m| m.len());
    if size > 0 && size + line.len() as u64 + 1 > limit {
        std::fs::rename(&file, dir.join(OLD_FILE_NAME))?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)?;
    writeln!(f, "{line}")
}

/// Today's date as `2026-12-13`, for the diagnostics file's name.
pub fn today() -> String {
    let t = time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    format!("{:04}-{:02}-{:02}", t.year(), u8::from(t.month()), t.day())
}

fn stamp() -> String {
    let t = time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

/// Writes panics into `log` (redacted, with the source file's name and line only), then runs the
/// hook that was there before.
pub fn install_panic_hook(log: Arc<Log>) {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let what = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(no message)".to_owned());
        let place = info.location().map(|l| {
            let file = Path::new(l.file())
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            format!(" at {file}:{}", l.line())
        });
        let thread = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_owned();
        log.error(format!(
            "panic in thread {thread}{}: {what}",
            place.unwrap_or_default()
        ));
        before(info);
    }));
}

/// The system for the diagnostics, found by the window layer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Environment {
    /// The operating system with version and build (see [`os_description`]).
    pub os: String,
    /// `WebView2 <version>` on Windows, `WebKitGTK <version>` on Linux, if known.
    pub webview: Option<String>,
}

/// The operating system, its version and build: `Windows 11 Pro 24H2 (build 26100.1234)`,
/// `macOS 15.2 (build 24C101)`, or the Linux distribution's name and the kernel.
pub fn os_description() -> String {
    let arch = std::env::consts::ARCH;
    let name = os::name().unwrap_or_else(|| std::env::consts::OS.to_owned());
    format!("{name}, {arch}")
}

/// Whether the taskbar is light (Windows: the default Windows mode "Light"), so the tray icon is
/// drawn in dark ink; elsewhere `false` (desktop panels are mostly dark).
pub fn light_taskbar() -> bool {
    os::light_taskbar()
}

/// Whether programs are to be light (Windows: the app mode); `None` where that is not known before
/// a window is there.
pub fn light_apps() -> Option<bool> {
    os::light_apps()
}

#[cfg(windows)]
mod os {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
    };

    const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    /// A text value below [`KEY`] (read only).
    fn text(value: &str) -> Option<String> {
        let key = wide(KEY);
        let value = wide(value);
        let mut buf = vec![0u16; 256];
        let mut size = u32::try_from(buf.len() * 2).ok()?;
        // SAFETY: the strings are NUL-terminated UTF-16; `buf` holds `size` bytes, the call
        // writes at most that many and updates `size`.
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if status != 0 {
            return None;
        }
        buf.truncate(size as usize / 2);
        while buf.last() == Some(&0) {
            buf.pop();
        }
        let s = String::from_utf16_lossy(&buf).trim().to_owned();
        (!s.is_empty()).then_some(s)
    }

    /// A number below [`KEY`] (read only).
    fn number(value: &str) -> Option<u32> {
        number_in(HKEY_LOCAL_MACHINE, KEY, value)
    }

    /// The number `value` below `key` of `root` (read only).
    fn number_in(root: HKEY, key: &str, value: &str) -> Option<u32> {
        let key = wide(key);
        let value = wide(value);
        let mut n: u32 = 0;
        let mut size: u32 = 4;
        // SAFETY: the strings are NUL-terminated UTF-16; `n` holds the 4 bytes of a DWORD.
        let status = unsafe {
            RegGetValueW(
                root,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&raw mut n).cast(),
                &mut size,
            )
        };
        (status == 0).then_some(n)
    }

    pub(super) fn light_taskbar() -> bool {
        number_in(
            HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            "SystemUsesLightTheme",
        ) == Some(1)
    }

    pub(super) fn light_apps() -> Option<bool> {
        // without the value (before it was ever changed) programs are light
        Some(
            number_in(
                HKEY_CURRENT_USER,
                r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "AppsUseLightTheme",
            ) != Some(0),
        )
    }

    pub(super) fn name() -> Option<String> {
        let product = text("ProductName")?;
        let build = text("CurrentBuild").unwrap_or_default();
        let build_no: u32 = build.parse().unwrap_or(0);
        // Windows 11 still calls itself Windows 10 here; its builds start at 22000
        let product = if build_no >= 22000 {
            product.replacen("Windows 10", "Windows 11", 1)
        } else {
            product
        };
        let mut out = product;
        if let Some(v) = text("DisplayVersion") {
            out.push(' ');
            out.push_str(&v);
        }
        if !build.is_empty() {
            match number("UBR") {
                Some(ubr) => out.push_str(&format!(" (build {build}.{ubr})")),
                None => out.push_str(&format!(" (build {build})")),
            }
        }
        Some(out)
    }
}

#[cfg(target_os = "macos")]
mod os {
    /// The menu bar icon is a template image that macOS draws in the menu bar's own colour.
    pub(super) fn light_taskbar() -> bool {
        false
    }

    pub(super) fn light_apps() -> Option<bool> {
        None
    }

    /// `macOS 15.2 (build 24C101)` from `sw_vers`.
    pub(super) fn name() -> Option<String> {
        let ask = |flag: &str| {
            std::process::Command::new("/usr/bin/sw_vers")
                .arg(flag)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        super::mac_name(
            ask("-productName"),
            ask("-productVersion"),
            ask("-buildVersion"),
        )
    }
}

/// The name of a macOS from what `sw_vers` says: `macOS 15.2 (build 24C101)`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn mac_name(
    product: Option<String>,
    version: Option<String>,
    build: Option<String>,
) -> Option<String> {
    let mut out = product.unwrap_or_else(|| "macOS".to_owned());
    if let Some(v) = version {
        out.push(' ');
        out.push_str(&v);
    }
    if let Some(b) = build {
        out.push_str(&format!(" (build {b})"));
    }
    Some(out)
}

#[cfg(not(any(windows, target_os = "macos")))]
mod os {
    pub(super) fn light_taskbar() -> bool {
        false
    }

    pub(super) fn light_apps() -> Option<bool> {
        None
    }

    /// `PRETTY_NAME` from `/etc/os-release` and the kernel version.
    pub(super) fn name() -> Option<String> {
        let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        let pretty = release
            .lines()
            .find_map(|l| l.strip_prefix("PRETTY_NAME="))
            .map(|v| v.trim_matches('"').to_owned());
        let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .ok()
            .map(|k| k.trim().to_owned());
        match (pretty, kernel) {
            (Some(p), Some(k)) => Some(format!("{p}, kernel {k}")),
            (Some(p), None) => Some(p),
            (None, Some(k)) => Some(format!("Linux, kernel {k}")),
            (None, None) => None,
        }
    }
}

/// Builds the diagnostics text from its parts; every line goes through `log`'s redactor.
pub(crate) fn report(
    log: &Log,
    head: &[(&str, String)],
    sections: &[(&str, Vec<String>)],
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Lectoscan diagnostics");
    let _ = writeln!(
        out,
        "Holds no private data: addresses, IDs, names and folders are replaced by placeholders."
    );
    let _ = writeln!(out);
    let width = head.iter().map(|(k, _)| k.len()).max().unwrap_or(0);
    for (k, v) in head {
        let _ = writeln!(out, "{k:width$}  {}", log.redact(v));
    }
    for (title, lines) in sections {
        let _ = writeln!(out);
        let _ = writeln!(out, "{title}");
        for l in lines {
            let _ = writeln!(out, "  {}", log.redact(l));
        }
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "Log (redacted)");
    // the lines were redacted when written; redacting again only catches values registered later
    out.push_str(&log.redact(&log.text()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_is_named_with_version_and_build() {
        let s = |v: &str| Some(v.to_owned());
        assert_eq!(
            mac_name(s("macOS"), s("15.2"), s("24C101")).as_deref(),
            Some("macOS 15.2 (build 24C101)")
        );
        assert_eq!(mac_name(None, None, None).as_deref(), Some("macOS"));
    }

    #[test]
    fn path_words_are_no_user_names() {
        // in a container HOME can be /github/home or /root: "home" must not be blanked
        // everywhere, or paths like /home/erika/... are no longer recognised as paths
        for w in [
            "home", "Home", "root", "users", "user", "runner", "github", "", "a",
        ] {
            assert!(!worth_protecting_as_user(w), "{w:?}");
        }
        for w in ["erika", "Erika Musterfrau", "maxmuster", "jo"] {
            assert!(worth_protecting_as_user(w), "{w:?}");
        }
    }
}
