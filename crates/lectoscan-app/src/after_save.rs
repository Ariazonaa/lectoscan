//! What happens with a document after it is saved, like ScanSnap Home's Quick Menu: open it,
//! show it in its folder, open it with a program the user picked, put it into a new e-mail, or
//! print it (see [`crate::profiles::Profile::after_save`]); and the text of the notification
//! after saving.
//!
//! Nothing here goes through a shell: every program gets its arguments one by one. [`plan`]
//! only describes what to start ([`Launch`]), so the tests check it without starting anything;
//! a [`Runner`] carries it out ([`System`] for real).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::i18n::{t, tf};

/// What a profile does with each document once it is saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AfterSave {
    /// Nothing (the window shows what was saved).
    #[default]
    Nothing,
    /// Open it with the system's program for it (several documents: their folder).
    Open,
    /// Show it selected in its folder.
    ShowFolder,
    /// Open it with the program in the profile's `open_with`.
    OpenWith,
    /// A new e-mail in the mail program with the file attached; the user sends it.
    Email,
    /// Print it; the window asks first, every time.
    Print,
}

/// The system a plan is made for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Os {
    /// Simple MAPI for e-mails, the PDF program's "print" command for printing.
    Windows,
    /// Apple Mail for e-mails; printing with `lp` at the path given, when there is one; programs
    /// to open with are app bundles (`.app`), started with `open -a`.
    Mac { lp: Option<PathBuf> },
    /// `xdg-email` for e-mails; printing with `lp` at the path given, when there is one.
    Unix { lp: Option<PathBuf> },
}

/// `open`, which macOS uses to open files, folders and apps.
pub const MAC_OPEN: &str = "/usr/bin/open";

impl Os {
    /// This system (on macOS and Linux: with `lp` looked up in `PATH`).
    pub fn this() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Mac {
                lp: find_program("lp", std::env::var_os("PATH")),
            }
        } else {
            Os::Unix {
                lp: find_program("lp", std::env::var_os("PATH")),
            }
        }
    }
}

/// One thing to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    /// Open a file or folder with the system's program for it.
    Open(PathBuf),
    /// Show the file selected in its folder (Explorer; elsewhere the folder opens).
    Reveal(PathBuf),
    /// Start `program` with `args`, each one argument, never through a shell. `wait`: wait
    /// for it to end and count a failure exit as an error (`lp` only queues and ends at once).
    Run {
        program: PathBuf,
        args: Vec<OsString>,
        wait: bool,
    },
    /// Windows: print the file with the "print" command of its program.
    Print(PathBuf),
    /// Windows: a new e-mail in the default mail program (Simple MAPI) with `files` attached.
    Mail {
        subject: String,
        files: Vec<PathBuf>,
        recipients: Vec<String>,
    },
    /// macOS: a new e-mail in Apple Mail with `files` attached (`open -a Mail`).
    AppleMail(Vec<PathBuf>),
}

/// Carries out a [`Launch`]; the tests use one that only records.
pub trait Runner {
    /// Starts it; an error in the user's language.
    fn run(&self, launch: &Launch) -> Result<(), String>;
}

/// Runs every launch in order; stops at the first error.
pub fn run_all(runner: &dyn Runner, launches: &[Launch]) -> Result<(), String> {
    launches.iter().try_for_each(|l| runner.run(l))
}

/// What to start for `action` on the saved `files` (the main files of one or more documents):
/// `program` is the profile's program for [`AfterSave::OpenWith`]. Only existing PDF and JPEG
/// files with a full path are taken.
pub fn plan(
    action: AfterSave,
    files: &[PathBuf],
    program: &Path,
    os: &Os,
) -> Result<Vec<Launch>, String> {
    plan_with_recipients(action, files, program, "", os)
}

/// Like [`plan`], with the optional recipients from the saved document's profile.
pub fn plan_with_recipients(
    action: AfterSave,
    files: &[PathBuf],
    program: &Path,
    email_to: &str,
    os: &Os,
) -> Result<Vec<Launch>, String> {
    if action == AfterSave::Nothing {
        return Ok(Vec::new());
    }
    check_files(files)?;
    let first = files[0].clone();
    Ok(match action {
        AfterSave::Nothing => Vec::new(),
        // several documents (or JPEG pages) would open as many windows: their folder instead
        AfterSave::Open => match common_folder(files) {
            Some(dir) if files.len() > 1 => vec![Launch::Open(dir)],
            _ => vec![Launch::Open(first)],
        },
        AfterSave::ShowFolder => vec![Launch::Reveal(first)],
        AfterSave::OpenWith => {
            check_program(program)?;
            let paths = files.iter().map(|f| f.clone().into_os_string());
            if matches!(os, Os::Mac { .. }) && is_app_bundle(program) {
                vec![open_with_app(program, files)]
            } else {
                let (program, first) = starts(program);
                vec![Launch::Run {
                    program,
                    args: first.into_iter().chain(paths).collect(),
                    wait: false,
                }]
            }
        }
        AfterSave::Email => {
            let recipients = recipients(email_to)?;
            vec![match os {
                Os::Windows => Launch::Mail {
                    subject: subject(files),
                    files: files.to_vec(),
                    recipients,
                },
                Os::Mac { .. } if recipients.is_empty() => Launch::AppleMail(files.to_vec()),
                Os::Mac { .. } => addressed_apple_mail(files, &recipients),
                Os::Unix { .. } => xdg_email(&subject(files), files, &recipients),
            }]
        }
        AfterSave::Print => match os {
            Os::Windows => files.iter().cloned().map(Launch::Print).collect(),
            Os::Mac { lp: Some(lp) } | Os::Unix { lp: Some(lp) } => vec![Launch::Run {
                program: lp.clone(),
                // the paths are absolute: none can be taken for an option
                args: files.iter().map(|f| f.clone().into_os_string()).collect(),
                wait: true,
            }],
            Os::Mac { lp: None } | Os::Unix { lp: None } => return Err(t("after.no_lp")),
        },
    })
}

/// Accept ASCII local parts and convert international domains to ASCII. No options, headers, display names, URL escapes
/// or control characters, even in settings imported from elsewhere.
pub(crate) fn recipients(value: &str) -> Result<Vec<String>, String> {
    if value.len() > 2048 || value.chars().any(char::is_control) {
        return Err(t("after.invalid_email"));
    }
    let value = value.trim_matches(' ');
    if value.is_empty() {
        return Ok(Vec::new());
    }
    value
        .strip_suffix([',', ';'])
        .unwrap_or(value)
        .split([',', ';'])
        .map(|part| part.trim_matches(' '))
        .map(|address| {
            let Some((local, domain)) = address.split_once('@') else {
                return Err(t("after.invalid_email"));
            };
            // Use the existing URL parser for IDNA only. Reject URL syntax before
            // parsing and append a fixed label so numeric names are never rewritten as IPs.
            let url;
            let domain = if domain.is_ascii() {
                domain
            } else {
                if !domain
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-'))
                {
                    return Err(t("after.invalid_email"));
                }
                url = reqwest::Url::parse(&format!("https://{domain}.invalid"))
                    .map_err(|_| t("after.invalid_email"))?;
                url.host_str()
                    .and_then(|host| host.strip_suffix(".invalid"))
                    .ok_or_else(|| t("after.invalid_email"))?
            };
            let valid = local.len() + 1 + domain.len() <= 254
                && local.len() <= 64
                && !local.starts_with('-')
                && local.split('.').all(|part| {
                    !part.is_empty()
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"!$'*+=^_`{|}~-".contains(&b))
                })
                && domain.contains('.')
                && domain.split('.').all(|label| {
                    (1..=63).contains(&label.len())
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                });
            valid
                .then(|| format!("{local}@{domain}"))
                .ok_or_else(|| t("after.invalid_email"))
        })
        .collect()
}

/// Only a fixed script goes to -e. Addresses and file paths are individual argv entries.
fn addressed_apple_mail(files: &[PathBuf], recipients: &[String]) -> Launch {
    const SCRIPT: &str = r#"on run argv
    set n to (item 1 of argv) as integer
    set recipientList to items 2 thru (n + 1) of argv
    set attachmentFiles to {}
    repeat with filePath in (items (n + 2) thru -1 of argv)
        set end of attachmentFiles to (POSIX file (contents of filePath) as alias)
    end repeat
    tell application "Mail"
        set theMessage to make new outgoing message with properties {visible:true}
        tell theMessage
            repeat with mailboxAddress in recipientList
                make new to recipient at end of to recipients with properties {address:(contents of mailboxAddress)}
            end repeat
            tell content
                repeat with theFile in attachmentFiles
                    make new attachment with properties {file name:(contents of theFile)} at after the last paragraph
                end repeat
            end tell
        end tell
        activate
    end tell
end run"#;
    let mut args = vec![
        "-e".into(),
        SCRIPT.into(),
        recipients.len().to_string().into(),
    ];
    args.extend(recipients.iter().map(OsString::from));
    args.extend(files.iter().map(|p| p.as_os_str().to_owned()));
    Launch::Run {
        program: "/usr/bin/osascript".into(),
        args,
        wait: true,
    }
}

/// `xdg-email` with the subject and each file attached; it opens the user's mail program with
/// a new message and sends nothing.
pub fn xdg_email(subject: &str, files: &[PathBuf], recipients: &[String]) -> Launch {
    let mut args: Vec<OsString> = vec!["--utf8".into(), "--subject".into(), subject.into()];
    for f in files {
        args.push("--attach".into());
        args.push(f.clone().into_os_string());
    }
    args.extend(recipients.iter().map(OsString::from));
    Launch::Run {
        program: PathBuf::from("xdg-email"),
        args,
        wait: false,
    }
}

/// The e-mail's subject: the files' names without extension.
pub fn subject(files: &[PathBuf]) -> String {
    let mut names: Vec<String> = Vec::new();
    for f in files {
        let name = f
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names.join(", ")
}

/// The folder all `files` are in, if they share one.
fn common_folder(files: &[PathBuf]) -> Option<PathBuf> {
    let dir = files.first()?.parent()?;
    files
        .iter()
        .all(|f| f.parent() == Some(dir))
        .then(|| dir.to_path_buf())
}

/// Whether `path` is a scan Lectoscan saves: an existing PDF or JPEG file with a full path. A
/// program is never handed anything else.
pub fn is_scan_file(path: &Path) -> bool {
    path.is_absolute()
        && path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            ["pdf", "jpg", "jpeg"]
                .iter()
                .any(|x| e.eq_ignore_ascii_case(x))
        })
        && path.is_file()
}

/// Every one of `files` is a scan (see [`is_scan_file`]), and there is one at least.
pub fn check_files(files: &[PathBuf]) -> Result<(), String> {
    if files.is_empty() {
        return Err(t("after.no_file"));
    }
    match files.iter().find(|f| !is_scan_file(f)) {
        Some(f) => Err(tf("after.file_missing", &[("name", &file_name(f))])),
        None => Ok(()),
    }
}

/// macOS: `open -a <app> <files>`, which opens the files with the app bundle `app`. The paths
/// are absolute: none can be taken for an option of `open`.
pub fn open_with_app(app: &Path, files: &[PathBuf]) -> Launch {
    let mut args: Vec<OsString> = vec!["-a".into(), app.as_os_str().to_owned()];
    args.extend(files.iter().map(|f| f.clone().into_os_string()));
    Launch::Run {
        program: PathBuf::from(MAC_OPEN),
        args,
        wait: false,
    }
}

/// Whether `path` is an app bundle (a folder `<name>.app`), as macOS keeps its programs.
pub fn is_app_bundle(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("app"))
        && path.is_dir()
}

/// What to start for the user's program or script at `path`, and with which arguments before the
/// files: on Windows a PowerShell script needs PowerShell. It hands every argument on as it is,
/// which a batch file would not: names read from a letter may hold `&` or `%`.
pub fn starts(path: &Path) -> (PathBuf, Vec<OsString>) {
    if !cfg!(windows) || !has_ext(path, "ps1") {
        return (path.to_path_buf(), Vec::new());
    }
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let shell = Path::new(&windows).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let mut args: Vec<OsString> = [
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
    ]
    .map(Into::into)
    .to_vec();
    args.push(path.as_os_str().to_owned());
    (shell, args)
}

fn has_ext(path: &Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

/// Whether `path` may be started as the program to open documents with: an existing program
/// file with a full path. On Windows an `.exe` or a PowerShell script (see [`starts`]; batch
/// files and shortcuts would run through other programs); on macOS an app bundle or an executable file; elsewhere an executable file,
/// not a `.desktop` entry.
pub fn check_program(path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err(t("after.program_none"));
    }
    let name = file_name(path);
    if cfg!(target_os = "macos") && path.is_absolute() && is_app_bundle(path) {
        return Ok(());
    }
    if !path.is_absolute() || !path.is_file() {
        return Err(tf("after.program_missing", &[("name", &name)]));
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if cfg!(windows) {
        if ext != "exe" && ext != "ps1" {
            return Err(t("after.program_not_exe"));
        }
        return Ok(());
    }
    if ext == "desktop" {
        return Err(t("after.program_desktop"));
    }
    if !is_executable(path) {
        return Err(tf("after.program_not_executable", &[("name", &name)]));
    }
    Ok(())
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// The executable file `name` in one of the folders of `path` (a `PATH` value), if any.
pub fn find_program(name: &str, path: Option<OsString>) -> Option<PathBuf> {
    std::env::split_paths(&path?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|p| is_executable(p))
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The notification's text after saving a document with the main `files` (none: sent to
/// Paperless-ngx only) under `title`: only its file name and folder, never what the document
/// says.
pub fn notification_text(files: &[PathBuf], title: &str) -> String {
    let Some(first) = files.first() else {
        return tf("notify.sent", &[("name", title)]);
    };
    // several JPEG pages: the document's name instead of the first page's file
    let name = if files.len() == 1 {
        file_name(first)
    } else {
        title.to_owned()
    };
    let folder = first.parent().map(file_name).unwrap_or_default();
    tf("notify.saved", &[("name", &name), ("folder", &folder)])
}

/// What a click on the notification opens: the file, the folder of several, nothing without
/// a file on this PC.
pub fn click_target(files: &[PathBuf]) -> Option<PathBuf> {
    match files {
        [] => None,
        [one] => Some(one.clone()),
        [first, ..] => first.parent().map(Path::to_path_buf),
    }
}

/// A Windows toast with the title "Lectoscan" and `body`, as XML; a click starts the app's
/// handler (`activationType` foreground), which opens [`click_target`].
pub fn toast_xml(body: &str) -> String {
    format!(
        "<toast activationType=\"foreground\" launch=\"open\"><visual><binding \
         template=\"ToastGeneric\"><text>Lectoscan</text><text>{}</text></binding></visual>\
         </toast>",
        escape_markup(body)
    )
}

/// `s` for XML or the markup of Linux notifications: `&`, `<`, `>` and quotes as entities,
/// control characters as spaces.
pub fn escape_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // XML 1.0 has no place for other control characters
            c if c.is_control() && !matches!(c, '\n' | '\t') => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// A command for `program`. Started from an AppImage, `LD_LIBRARY_PATH` points at the
/// bundled libraries; the system's programs must load their own.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(target_os = "linux")]
    if let (Some(appdir), Some(paths)) = (
        std::env::var_os("APPDIR"),
        std::env::var_os("LD_LIBRARY_PATH"),
    ) {
        let own: Vec<_> = std::env::split_paths(&paths)
            .filter(|p| !p.starts_with(&appdir))
            .collect();
        match std::env::join_paths(own) {
            Ok(p) if !p.is_empty() => cmd.env("LD_LIBRARY_PATH", p),
            _ => cmd.env_remove("LD_LIBRARY_PATH"),
        };
    }
    cmd
}

/// Starts things for real.
pub struct System;

impl Runner for System {
    fn run(&self, launch: &Launch) -> Result<(), String> {
        match launch {
            Launch::Open(path) => {
                #[cfg(windows)]
                let opener = "explorer";
                #[cfg(target_os = "macos")]
                let opener = MAC_OPEN;
                #[cfg(all(unix, not(target_os = "macos")))]
                let opener = "xdg-open";
                spawn(command(opener).arg(path), Path::new(opener))
            }
            Launch::Reveal(file) => reveal(file),
            Launch::Run {
                program,
                args,
                wait,
            } => {
                let mut cmd = command(program);
                cmd.args(args);
                if *wait {
                    run_waiting(&mut cmd, program)
                } else {
                    spawn(&mut cmd, program)
                }
            }
            #[cfg(windows)]
            Launch::Print(file) => win::print(file),
            #[cfg(windows)]
            Launch::Mail {
                subject,
                files,
                recipients,
            } => win::new_mail(subject, files, recipients),
            #[cfg(not(windows))]
            Launch::Print(_) | Launch::Mail { .. } => Err(t("after.not_here")),
            #[cfg(target_os = "macos")]
            Launch::AppleMail(files) => apple_mail(files),
            #[cfg(not(target_os = "macos"))]
            Launch::AppleMail(_) => Err(t("after.not_here")),
        }
    }
}

/// The program could not be started: `xdg-email` missing has its own text.
fn start_error(program: &Path, e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound && program == Path::new("xdg-email") {
        return t("after.no_xdg_email");
    }
    tf(
        "after.program_failed",
        &[("name", &file_name(program)), ("error", &e.to_string())],
    )
}

fn spawn(cmd: &mut Command, program: &Path) -> Result<(), String> {
    let child = cmd.spawn().map_err(|e| start_error(program, &e))?;
    reap(child);
    Ok(())
}

/// Collects the program's end without waiting here: a child nobody waits for stays in the
/// process table as a zombie (Linux, macOS) until this app ends.
pub fn reap(mut child: std::process::Child) {
    std::thread::spawn(move || child.wait());
}

fn run_waiting(cmd: &mut Command, program: &Path) -> Result<(), String> {
    let out = cmd.output().map_err(|e| start_error(program, &e))?;
    if out.status.success() {
        return Ok(());
    }
    // Script errors can echo personal arguments. Report only the exit status.
    if program == Path::new("/usr/bin/osascript") {
        return Err(tf(
            "after.no_apple_mail",
            &[("error", &out.status.to_string())],
        ));
    }
    let mut said = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    if said.is_empty() {
        said = out.status.to_string();
    }
    Err(tf("after.print_failed", &[("error", &said)]))
}

/// A new message in Apple Mail with `files` attached: `open -a Mail` hands it the files, it
/// opens a new message with them and sends nothing. Waits for `open` (it ends at once) to see
/// whether Mail is there.
#[cfg(target_os = "macos")]
fn apple_mail(files: &[PathBuf]) -> Result<(), String> {
    let out = command(MAC_OPEN)
        .args(["-a", "Mail"])
        .args(files)
        .output()
        .map_err(|e| tf("after.no_apple_mail", &[("error", &e.to_string())]))?;
    if out.status.success() {
        return Ok(());
    }
    let mut said = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    if said.is_empty() {
        said = out.status.to_string();
    }
    Err(tf("after.no_apple_mail", &[("error", &said)]))
}

/// Shows `file` selected in Explorer or the Finder; elsewhere opens its folder.
fn reveal(file: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // Explorer wants the switch and the quoted path as one argument; a path on Windows
        // never holds a quote
        spawn(
            Command::new("explorer").raw_arg(format!("/select,\"{}\"", file.display())),
            Path::new("explorer"),
        )
    }
    #[cfg(target_os = "macos")]
    {
        spawn(command(MAC_OPEN).arg("-R").arg(file), Path::new(MAC_OPEN))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    match file.parent() {
        Some(dir) => System.run(&Launch::Open(dir.to_path_buf())),
        None => Ok(()),
    }
}

/// Windows: Simple MAPI and the shell's "print" command.
#[cfg(windows)]
pub mod win {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt as _;
    use std::path::{Path, PathBuf};

    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::System::Mapi::{
        LPMAPISENDMAILW, MAPI_DIALOG, MAPI_LOGON_UI, MAPI_TO, MAPI_USER_ABORT, MapiFileDescW,
        MapiMessageW, MapiRecipDescW,
    };
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW,
    };
    use windows_sys::Win32::UI::Shell::ShellExecuteW;

    use crate::i18n::{t, tf};

    /// How `MAPISendMailW` is called: always with the mail program's window to write the
    /// message in (`MAPI_DIALOG`), so nothing is ever sent without the user.
    pub const FLAGS: u32 = MAPI_DIALOG | MAPI_LOGON_UI;

    /// `nPosition` of an attachment that is not placed in the text.
    pub const NO_POSITION: u32 = u32::MAX;

    fn wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    /// A Simple MAPI message with a subject and attachments: the strings it points to live in
    /// the vectors beside it (their buffers stay put when the `Mail` moves).
    pub struct Mail {
        subject: Vec<u16>,
        paths: Vec<Vec<u16>>,
        names: Vec<Vec<u16>>,
        files: Vec<MapiFileDescW>,
        _addresses: Vec<(Vec<u16>, Vec<u16>)>,
        _recipients: Vec<MapiRecipDescW>,
        message: MapiMessageW,
    }

    impl Mail {
        /// A draft with optional To recipients and attachments under their own names.
        pub fn new(subject: &str, files: &[PathBuf], to: &[String]) -> Mail {
            let mut paths: Vec<Vec<u16>> = files.iter().map(|f| wide(f.as_os_str())).collect();
            let mut names: Vec<Vec<u16>> = files
                .iter()
                .map(|f| wide(f.file_name().unwrap_or(f.as_os_str())))
                .collect();
            let mut subject = wide(OsStr::new(subject));
            let mut descs: Vec<MapiFileDescW> = paths
                .iter_mut()
                .zip(names.iter_mut())
                .map(|(path, name)| MapiFileDescW {
                    ulReserved: 0,
                    flFlags: 0,
                    nPosition: NO_POSITION,
                    lpszPathName: path.as_mut_ptr(),
                    lpszFileName: name.as_mut_ptr(),
                    lpFileType: std::ptr::null_mut(),
                })
                .collect();
            let mut addresses: Vec<_> = to
                .iter()
                .map(|a| (wide(OsStr::new(a)), wide(OsStr::new(&format!("SMTP:{a}")))))
                .collect();
            let mut recipients: Vec<_> = addresses
                .iter_mut()
                .map(|(name, address)| MapiRecipDescW {
                    ulRecipClass: MAPI_TO,
                    lpszName: name.as_mut_ptr(),
                    lpszAddress: address.as_mut_ptr(),
                    ..MapiRecipDescW::default()
                })
                .collect();
            let message = MapiMessageW {
                nRecipCount: recipients.len() as u32,
                lpRecips: if recipients.is_empty() {
                    std::ptr::null_mut()
                } else {
                    recipients.as_mut_ptr()
                },
                lpszSubject: subject.as_mut_ptr(),
                nFileCount: u32::try_from(descs.len()).unwrap_or(u32::MAX),
                lpFiles: descs.as_mut_ptr(),
                ..MapiMessageW::default()
            };
            Mail {
                subject,
                paths,
                names,
                files: descs,
                _addresses: addresses,
                _recipients: recipients,
                message,
            }
        }

        /// The message to hand to `MAPISendMailW`.
        pub fn message(&self) -> &MapiMessageW {
            &self.message
        }

        /// The attachments' descriptions.
        pub fn files(&self) -> &[MapiFileDescW] {
            &self.files
        }

        /// The subject and the files' paths and names as given to MAPI (without the NUL), for
        /// the tests.
        pub fn strings(&self) -> (String, Vec<String>, Vec<String>) {
            let text = |w: &[u16]| String::from_utf16_lossy(&w[..w.len().saturating_sub(1)]);
            (
                text(&self.subject),
                self.paths.iter().map(|p| text(p)).collect(),
                self.names.iter().map(|n| text(n)).collect(),
            )
        }
    }

    /// The mail program registered for Simple MAPI: the default value of `Software\Clients\Mail`,
    /// for the user or the machine. Without one the system's stub would only show its own error
    /// box.
    fn mail_client() -> Option<String> {
        [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
            .into_iter()
            .find_map(|root| value(root, r"Software\Clients\Mail", None))
    }

    /// The program chosen for e-mail in Windows' own settings ("Default apps"), by its class.
    fn mail_choice() -> Option<String> {
        const KEY: &str =
            r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\mailto\UserChoice";
        value(HKEY_CURRENT_USER, KEY, Some("ProgId"))
    }

    /// Whether classic Outlook is the person's mail program. The choice in Windows' settings counts:
    /// the one registered for Simple MAPI can be a leftover of a program long gone (issue #13).
    pub fn outlook_is_mine(choice: Option<&str>, client: Option<&str>) -> bool {
        match choice {
            Some(c) => is_outlook(c),
            None => client.is_none_or(is_outlook),
        }
    }

    /// The library `client` registered for Simple MAPI.
    fn client_dll(client: &str) -> Option<String> {
        let key = format!(r"Software\Clients\Mail\{client}");
        [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
            .into_iter()
            .find_map(|root| value(root, &key, Some("DLLPath")))
    }

    /// Whether a mail program registered with the library `dll` is gone: asking it would only show
    /// Windows' own error message.
    pub fn is_leftover(dll: Option<&str>) -> bool {
        dll.map(|d| Path::new(d.trim_matches('"')))
            .is_some_and(|d| d.is_absolute() && !d.exists())
    }

    /// Whether Outlook is started with the files instead of asked through Simple MAPI, which puts
    /// several files into one message but only works when `client`, registered for it, is Outlook.
    pub fn outlook_first(files: usize, client: Option<&str>) -> bool {
        files == 1 || !client.is_some_and(is_outlook)
    }

    fn is_outlook(name: &str) -> bool {
        name.to_lowercase().contains("outlook")
    }

    /// Where classic Outlook is installed: as programs are found by their name, else where its
    /// setup says.
    fn outlook() -> Option<PathBuf> {
        const APP: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths\OUTLOOK.EXE";
        const ROOT: &str = r"Software\Microsoft\Office\16.0\Outlook\InstallRoot";
        const SETUP: &str = r"Software\Microsoft\Office\ClickToRun\Configuration";
        let roots = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE];
        let named = roots.into_iter().filter_map(|root| value(root, APP, None));
        let named = named.map(|p| PathBuf::from(p.trim_matches('"')));
        let placed = [
            (ROOT, "Path", ""),
            (SETUP, "InstallationPath", r"root\Office16"),
        ];
        let placed = placed.into_iter().filter_map(|(key, name, below)| {
            let dir = PathBuf::from(value(HKEY_LOCAL_MACHINE, key, Some(name))?);
            Some(dir.join(below).join("OUTLOOK.EXE"))
        });
        named.chain(placed).find(|p| p.is_file())
    }

    /// The text `name` of `key` under `root` (`None`: its default value); `None` when there is none
    /// or it is empty.
    fn value(root: HKEY, key: &str, name: Option<&str>) -> Option<String> {
        let key = wide(OsStr::new(key));
        let name = name.map(|n| wide(OsStr::new(n)));
        let mut value = [0u16; 1024];
        let mut size = size_of_val(&value) as u32;
        // SAFETY: `key` and `name` are NUL-terminated UTF-16; a null value name reads the default
        // value; it goes into `value`, whose size in bytes is given.
        let status = unsafe {
            RegGetValueW(
                root,
                key.as_ptr(),
                name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                value.as_mut_ptr().cast(),
                &mut size,
            )
        };
        let text = value.split(|&c| c == 0).next().unwrap_or_default();
        (status == 0 && !text.is_empty()).then(|| String::from_utf16_lossy(text))
    }

    /// A new message without Simple MAPI: Outlook started with the file (`/a`, one message per file).
    pub fn through_outlook(
        outlook: Option<PathBuf>,
        files: &[PathBuf],
        to: &[String],
    ) -> Vec<super::Launch> {
        let Some(program) = outlook else {
            return Vec::new();
        };
        files
            .iter()
            .map(|f| super::Launch::Run {
                program: program.clone(),
                args: vec![
                    "/c".into(),
                    "ipm.note".into(),
                    "/m".into(),
                    mail_to(to, &super::subject(std::slice::from_ref(f))).into(),
                    "/a".into(),
                    f.clone().into_os_string(),
                ],
                wait: false,
            })
            .collect()
    }

    /// COM for the calling thread while `f` runs: the shell's verbs and some mail programs
    /// need a single-threaded apartment.
    fn with_com<R>(f: impl FnOnce() -> R) -> R {
        // SAFETY: plain call; a success (S_OK or S_FALSE) is paired with CoUninitialize below.
        let hr = unsafe {
            CoInitializeEx(
                std::ptr::null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };
        let r = f();
        if hr >= 0 {
            // SAFETY: pairs the successful CoInitializeEx on this thread.
            unsafe { CoUninitialize() };
        }
        r
    }

    /// What follows /m, with only the mailbox separators and query syntax left literal.
    fn mail_to(to: &[String], subject: &str) -> String {
        let mut out = String::new();
        for (i, address) in to.iter().enumerate() {
            if i > 0 {
                // a comma, as in a mailto: link, Outlook refuses to start with
                out.push(';');
            }
            encode(&mut out, address, true);
        }
        out.push_str("?subject=");
        encode(&mut out, subject, false);
        out
    }

    fn encode(out: &mut String, value: &str, address: bool) {
        for b in value.bytes() {
            if b.is_ascii_alphanumeric() || b"-_.".contains(&b) || (address && b == b'@') {
                out.push(b.into());
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }

    /// Opens a new message with `files` attached. A single file goes to Outlook itself where that is
    /// the mail program: some answer Simple MAPI with an error box only (seen with Microsoft 365).
    /// Else Simple MAPI, and Outlook itself when that brought no message.
    pub(super) fn new_mail(subject: &str, files: &[PathBuf], to: &[String]) -> Result<(), String> {
        let client = mail_client().filter(|c| !is_leftover(client_dll(c).as_deref()));
        let client = client.as_deref();
        let mine = outlook_is_mine(mail_choice().as_deref(), client);
        let direct = through_outlook(outlook().filter(|_| mine), files, to);
        let run = |l: &[super::Launch]| super::run_all(&super::System, l);
        if !direct.is_empty() && outlook_first(files.len(), client) && run(&direct).is_ok() {
            return Ok(());
        }
        let error = match client.map(|_| send_mail(&Mail::new(subject, files, to))) {
            Some(Ok(())) => return Ok(()),
            Some(Err(e)) => e,
            None => t("after.no_mail"),
        };
        if direct.is_empty() || outlook_first(files.len(), client) {
            return Err(error);
        }
        run(&direct)
    }

    /// Opens a new message in the default mail program with `mail`'s attachments (the call
    /// returns when the user sent or closed it).
    fn send_mail(mail: &Mail) -> Result<(), String> {
        let lib = wide(OsStr::new("mapi32.dll"));
        // SAFETY: `lib` is NUL-terminated UTF-16; a null handle means it is not there.
        let module = unsafe { LoadLibraryW(lib.as_ptr()) };
        if module.is_null() {
            return Err(t("after.no_mail"));
        }
        // SAFETY: the name is NUL-terminated ASCII; `None` when the function is missing. The
        // library stays loaded: the mail program may keep its window open after the call.
        let Some(proc) = (unsafe { GetProcAddress(module, c"MAPISendMailW".as_ptr().cast()) })
        else {
            return Err(t("after.no_mail"));
        };
        // SAFETY: MAPISendMailW has exactly the signature of LPMAPISENDMAILW (mapi.h).
        let send = unsafe {
            std::mem::transmute::<unsafe extern "system" fn() -> isize, LPMAPISENDMAILW>(proc)
        };
        let Some(send) = send else {
            return Err(t("after.no_mail"));
        };
        // SAFETY: the message and every string it points to live in `mail` for the call.
        match with_com(|| unsafe { send(0, 0, mail.message(), FLAGS, 0) }) {
            0 | MAPI_USER_ABORT => Ok(()),
            code => Err(tf("after.mail_failed", &[("code", &code.to_string())])),
        }
    }

    /// Prints `file` with the "print" command of the program it opens with.
    pub fn print(file: &std::path::Path) -> Result<(), String> {
        // SE_ERR_NOASSOC: no program, or one without a print command
        const NO_ASSOC: isize = 31;
        // SW_SHOWNORMAL: the PDF program may show its print progress
        const SHOW: i32 = 1;
        let verb = wide(OsStr::new("print"));
        let path = wide(file.as_os_str());
        // SAFETY: the strings are NUL-terminated UTF-16 and live for the call; a result above
        // 32 means success.
        let r = with_com(|| unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                path.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SHOW,
            )
        }) as isize;
        match r {
            r if r > 32 => Ok(()),
            NO_ASSOC => Err(t("after.no_print_verb")),
            r => Err(tf("after.print_failed", &[("error", &r.to_string())])),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_text_is_escaped() {
        let x = toast_xml("Saved: A & B <x> \"q\" 'a'\u{7}");
        assert!(x.contains("Saved: A &amp; B &lt;x&gt; &quot;q&quot; &apos;a&apos; "));
        assert!(!x.contains('\u{7}'));
    }

    #[test]
    fn subject_is_the_names_without_extension() {
        let files = [
            PathBuf::from("/d/Rechnung_2026.pdf"),
            PathBuf::from("/d/Brief.pdf"),
            PathBuf::from("/e/Brief.pdf"),
        ];
        assert_eq!(subject(&files), "Rechnung_2026, Brief");
    }
}
