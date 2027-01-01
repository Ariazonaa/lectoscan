//! What Lectoscan starts after saving (see `lectoscan_app::after_save`): the plans for each
//! action, checked without starting any program, the program path a profile may keep, and the
//! notification's text.

use std::cell::RefCell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use lectoscan_app::after_save::{
    AfterSave, Launch, Os, Runner, check_program, click_target, find_program, notification_text,
    open_with_app, plan, run_all, subject, xdg_email,
};
use lectoscan_app::i18n::{t, tf};

/// A fresh folder of its own for one test, removed when the test ends.
struct TempDir(PathBuf);

impl std::ops::Deref for TempDir {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir(name: &str) -> TempDir {
    let d = std::env::temp_dir().join(format!("lectoscan-after-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    TempDir(d)
}

/// A made-up saved file (its bytes do not matter: nothing opens it).
fn file(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, b"%PDF-1.7 made up").unwrap();
    p
}

/// A made-up program file: never started, only looked at.
fn program(dir: &Path) -> PathBuf {
    let name = if cfg!(windows) {
        "editor.exe"
    } else {
        "editor"
    };
    let p = dir.join(name);
    std::fs::write(&p, b"not a program").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    p
}

fn os_strings(files: &[PathBuf]) -> Vec<OsString> {
    files.iter().map(|f| f.clone().into_os_string()).collect()
}

/// Records what it is asked to start; fails on the `fail_at`-th launch (counting from 0).
#[derive(Default)]
struct Recorder {
    seen: RefCell<Vec<Launch>>,
    fail_at: Option<usize>,
}

impl Runner for Recorder {
    fn run(&self, launch: &Launch) -> Result<(), String> {
        let n = self.seen.borrow().len();
        self.seen.borrow_mut().push(launch.clone());
        if self.fail_at == Some(n) {
            return Err("failed".into());
        }
        Ok(())
    }
}

const UNIX_LP: &str = "/usr/bin/lp";

fn unix(lp: bool) -> Os {
    Os::Unix {
        lp: lp.then(|| PathBuf::from(UNIX_LP)),
    }
}

fn mac(lp: bool) -> Os {
    Os::Mac {
        lp: lp.then(|| PathBuf::from(UNIX_LP)),
    }
}

#[test]
fn nothing_starts_nothing() {
    let d = dir("nothing");
    let f = file(&d, "Brief.pdf");
    for os in [Os::Windows, unix(true)] {
        assert_eq!(
            plan(
                AfterSave::Nothing,
                std::slice::from_ref(&f),
                Path::new(""),
                &os
            ),
            Ok(Vec::new())
        );
    }
    // not even a file is needed for nothing
    assert_eq!(
        plan(AfterSave::Nothing, &[], Path::new(""), &Os::Windows),
        Ok(Vec::new())
    );
}

#[test]
fn open_takes_the_file_and_the_folder_of_several() {
    let d = dir("open");
    let one = file(&d, "Rechnung.pdf");
    let two = file(&d, "Rechnung_02.pdf");
    assert_eq!(
        plan(
            AfterSave::Open,
            std::slice::from_ref(&one),
            Path::new(""),
            &Os::Windows
        ),
        Ok(vec![Launch::Open(one.clone())])
    );
    assert_eq!(
        plan(
            AfterSave::Open,
            &[one.clone(), two],
            Path::new(""),
            &unix(false)
        ),
        Ok(vec![Launch::Open(d.clone())])
    );
    assert_eq!(
        plan(
            AfterSave::ShowFolder,
            std::slice::from_ref(&one),
            Path::new(""),
            &Os::Windows
        ),
        Ok(vec![Launch::Reveal(one)])
    );
}

#[test]
fn open_with_hands_each_file_as_its_own_argument() {
    let d = dir("open-with");
    let prog = program(&d);
    // spaces and characters a shell would take apart stay inside one argument
    let files = [
        file(&d, "Rechnung Musterwerke & Co; 2026.pdf"),
        file(&d, "Seite $HOME 2.jpg"),
    ];
    let expected = vec![Launch::Run {
        program: prog.clone(),
        args: os_strings(&files),
        wait: false,
    }];
    // on macOS a program file (not an app bundle) is started as it is, too
    for os in [Os::Windows, unix(false), mac(false)] {
        assert_eq!(
            plan(AfterSave::OpenWith, &files, &prog, &os),
            Ok(expected.clone())
        );
    }
}

#[test]
fn open_with_needs_a_program_file() {
    let d = dir("program");
    let f = file(&d, "Brief.pdf");
    assert_eq!(check_program(Path::new("")), Err(t("after.program_none")));
    // a name without a path would be looked up in PATH: only a full path counts
    let bare = if cfg!(windows) { "notepad.exe" } else { "sh" };
    assert_eq!(
        check_program(Path::new(bare)),
        Err(tf("after.program_missing", &[("name", bare)]))
    );
    let gone = d.join(if cfg!(windows) { "gone.exe" } else { "gone" });
    assert_eq!(
        check_program(&gone),
        Err(tf(
            "after.program_missing",
            &[("name", &gone.file_name().unwrap().to_string_lossy())]
        ))
    );
    // a folder is no program
    assert!(check_program(&d).is_err());
    let prog = program(&d);
    assert_eq!(check_program(&prog), Ok(()));
    // nothing is planned with a program that is refused
    assert_eq!(
        plan(AfterSave::OpenWith, &[f], &gone, &Os::Windows).map(|_| ()),
        check_program(&gone)
    );
}

#[cfg(windows)]
#[test]
fn windows_takes_exe_files_and_powershell_scripts_only() {
    let d = dir("exe");
    // batch files and shortcuts would run through cmd.exe or Explorer
    for name in ["run.bat", "run.cmd", "Editor.lnk", "page.pdf"] {
        let p = file(&d, name);
        assert_eq!(check_program(&p), Err(t("after.program_not_exe")), "{name}");
    }
    use lectoscan_app::after_save::starts;
    let upper = file(&d, "EDITOR.EXE");
    assert_eq!(check_program(&upper), Ok(()));
    assert_eq!(starts(&upper), (upper.clone(), Vec::new()));
    // a script needs PowerShell, which hands the files on as they are
    let script = file(&d, "my script.ps1");
    assert_eq!(check_program(&script), Ok(()));
    let (shell, args) = starts(&script);
    assert!(shell.is_absolute() && shell.ends_with("powershell.exe"));
    assert_eq!(
        args[args.len() - 2..],
        ["-File".into(), script.into_os_string()]
    );
}

#[cfg(unix)]
#[test]
fn linux_takes_executable_files_but_no_desktop_entries() {
    use std::os::unix::fs::PermissionsExt as _;
    let d = dir("unix-program");
    let entry = d.join("editor.desktop");
    std::fs::write(&entry, "[Desktop Entry]\nExec=editor %F\n").unwrap();
    std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(check_program(&entry), Err(t("after.program_desktop")));
    let plain = d.join("notes");
    std::fs::write(&plain, "text").unwrap();
    std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        check_program(&plain),
        Err(tf("after.program_not_executable", &[("name", "notes")]))
    );
}

#[test]
fn only_saved_scans_are_handed_on() {
    let d = dir("files");
    let prog = program(&d);
    let pdf = file(&d, "Brief.pdf");
    let other = file(&d, "Brief.txt");
    assert_eq!(
        plan(AfterSave::Email, &[], &prog, &Os::Windows),
        Err(t("after.no_file"))
    );
    for bad in [
        other,
        d.join("gone.pdf"),
        PathBuf::from("relative.pdf"),
        prog.clone(),
    ] {
        let name = bad.file_name().unwrap().to_string_lossy().into_owned();
        for action in [
            AfterSave::Open,
            AfterSave::ShowFolder,
            AfterSave::OpenWith,
            AfterSave::Email,
            AfterSave::Print,
        ] {
            assert_eq!(
                plan(action, &[pdf.clone(), bad.clone()], &prog, &Os::Windows),
                Err(tf("after.file_missing", &[("name", &name)])),
                "{action:?} {name}"
            );
        }
    }
}

#[test]
fn email_on_windows_is_one_mapi_message_with_every_file() {
    let d = dir("mail-win");
    let files = [file(&d, "Rechnung.pdf"), file(&d, "Lieferschein.pdf")];
    assert_eq!(
        plan(AfterSave::Email, &files, Path::new(""), &Os::Windows),
        Ok(vec![Launch::Mail {
            recipients: vec![],
            subject: "Rechnung, Lieferschein".into(),
            files: files.to_vec(),
        }])
    );
}

#[test]
fn email_on_linux_asks_xdg_email_with_subject_and_attachments() {
    let d = dir("mail-linux");
    let files = [file(&d, "Rechnung März.pdf"), file(&d, "Beleg.jpg")];
    let mut args: Vec<OsString> = ["--utf8", "--subject", "Rechnung März, Beleg"]
        .into_iter()
        .map(OsString::from)
        .collect();
    for f in &files {
        args.push("--attach".into());
        args.push(f.clone().into_os_string());
    }
    let expected = Launch::Run {
        program: PathBuf::from("xdg-email"),
        args,
        wait: false,
    };
    assert_eq!(xdg_email("Rechnung März, Beleg", &files, &[]), expected);
    assert_eq!(
        plan(AfterSave::Email, &files, Path::new(""), &unix(true)),
        Ok(vec![expected])
    );
    // no recipient, no text, no option that sends: the user sends it from the mail program
    let Launch::Run { args, .. } = xdg_email("x", &files, &[]) else {
        unreachable!()
    };
    assert!(
        !args
            .iter()
            .any(|a| a == "--body" || a == "--cc" || a == "--bcc")
    );
}

#[test]
fn email_on_macos_hands_every_file_to_apple_mail() {
    let d = dir("mail-mac");
    let files = [file(&d, "Rechnung März.pdf"), file(&d, "Beleg.jpg")];
    assert_eq!(
        plan(AfterSave::Email, &files, Path::new(""), &mac(true)),
        Ok(vec![Launch::AppleMail(files.to_vec())])
    );
}

#[test]
fn print_on_macos_queues_with_lp_or_says_it_is_missing() {
    let d = dir("print-mac");
    let files = [file(&d, "A.pdf")];
    assert_eq!(
        plan(AfterSave::Print, &files, Path::new(""), &mac(true)),
        Ok(vec![Launch::Run {
            program: PathBuf::from(UNIX_LP),
            args: os_strings(&files),
            wait: true,
        }])
    );
    assert_eq!(
        plan(AfterSave::Print, &files, Path::new(""), &mac(false)),
        Err(t("after.no_lp"))
    );
}

#[test]
fn macos_opens_with_an_app_bundle_through_open() {
    // only the plan: no app bundle is made, nothing is started
    let app = Path::new("/Applications/Preview Test.app");
    let files = [
        PathBuf::from("/Users/x/Scans/Brief.pdf"),
        PathBuf::from("/Users/x/Scans/Seite 2.jpg"),
    ];
    let mut args: Vec<OsString> = vec!["-a".into(), app.as_os_str().to_owned()];
    args.extend(os_strings(&files));
    assert_eq!(
        open_with_app(app, &files),
        Launch::Run {
            program: PathBuf::from(lectoscan_app::after_save::MAC_OPEN),
            args,
            wait: false,
        }
    );
}

#[test]
fn print_on_windows_uses_each_files_print_command() {
    let d = dir("print-win");
    let files = [file(&d, "A.pdf"), file(&d, "B.pdf")];
    assert_eq!(
        plan(AfterSave::Print, &files, Path::new(""), &Os::Windows),
        Ok(files.iter().cloned().map(Launch::Print).collect())
    );
}

#[test]
fn print_on_linux_queues_with_lp_or_says_it_is_missing() {
    let d = dir("print-linux");
    let files = [file(&d, "A.pdf"), file(&d, "B.jpg")];
    assert_eq!(
        plan(AfterSave::Print, &files, Path::new(""), &unix(true)),
        Ok(vec![Launch::Run {
            program: PathBuf::from(UNIX_LP),
            args: os_strings(&files),
            wait: true,
        }])
    );
    assert_eq!(
        plan(AfterSave::Print, &files, Path::new(""), &unix(false)),
        Err(t("after.no_lp"))
    );
}

#[test]
fn the_runner_gets_each_launch_in_order_and_stops_at_an_error() {
    let d = dir("runner");
    let files = [file(&d, "A.pdf"), file(&d, "B.pdf"), file(&d, "C.pdf")];
    let launches = plan(AfterSave::Print, &files, Path::new(""), &Os::Windows).unwrap();
    let all = Recorder::default();
    assert_eq!(run_all(&all, &launches), Ok(()));
    assert_eq!(*all.seen.borrow(), launches);
    let failing = Recorder {
        fail_at: Some(1),
        ..Recorder::default()
    };
    assert_eq!(run_all(&failing, &launches), Err("failed".into()));
    assert_eq!(failing.seen.borrow().len(), 2);
}

#[test]
fn lp_is_found_in_the_path() {
    let d = dir("path");
    let bin = d.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let lp = bin.join("lp");
    std::fs::write(&lp, b"not a program").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&lp, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = std::env::join_paths([d.join("empty"), bin.clone()]).unwrap();
    assert_eq!(find_program("lp", Some(path)), Some(lp));
    let none = std::env::join_paths([d.join("empty")]).unwrap();
    assert_eq!(find_program("lp", Some(none)), None);
    assert_eq!(find_program("lp", None), None);
}

#[test]
fn the_notification_names_file_and_folder_never_the_text() {
    let root = dir("notify");
    let d = root.join("Steuer 2026");
    std::fs::create_dir_all(&d).unwrap();
    let f = d.join("2026-12-19 Bescheid.pdf");
    // what a document says about itself (here as its title) never reaches the notification
    let secret = "Kontoauszug IBAN DE00 1234 Kontostand 4711,00";
    let text = notification_text(std::slice::from_ref(&f), secret);
    assert_eq!(
        text,
        tf(
            "notify.saved",
            &[
                ("name", "2026-12-19 Bescheid.pdf"),
                ("folder", "Steuer 2026")
            ]
        )
    );
    assert!(!text.contains("IBAN") && !text.contains("4711"));
    // several JPEG pages: the document's name (the name it was saved under)
    let pages = [d.join("Fotos_01.jpg"), d.join("Fotos_02.jpg")];
    assert_eq!(
        notification_text(&pages, "Fotos"),
        tf(
            "notify.saved",
            &[("name", "Fotos"), ("folder", "Steuer 2026")]
        )
    );
    // sent to Paperless-ngx only: no file on this PC
    assert_eq!(
        notification_text(&[], "Bescheid"),
        tf("notify.sent", &[("name", "Bescheid")])
    );
    // a click opens the file, the folder of several pages, nothing without a file
    assert_eq!(click_target(std::slice::from_ref(&f)), Some(f));
    assert_eq!(click_target(&pages), Some(d.clone()));
    assert_eq!(click_target(&[]), None);
}

#[test]
fn the_subject_is_the_file_names() {
    assert_eq!(
        subject(&[PathBuf::from("/s/2026-12-19 Rechnung.pdf")]),
        "2026-12-19 Rechnung"
    );
}

#[cfg(windows)]
mod mapi {
    use std::path::PathBuf;

    use lectoscan_app::after_save::Launch;
    use lectoscan_app::after_save::win::{
        FLAGS, Mail, NO_POSITION, is_leftover, outlook_first, outlook_is_mine, through_outlook,
    };
    use windows_sys::Win32::System::Mapi::{MAPI_DIALOG, MAPI_LOGON_UI};

    /// The UTF-16 string at `p`, up to its NUL.
    fn read(p: *const u16) -> String {
        let mut len = 0;
        // SAFETY: `p` points into a NUL-terminated buffer the `Mail` keeps alive.
        unsafe {
            while *p.add(len) != 0 {
                len += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
        }
    }

    #[test]
    fn addressed_mail_owns_its_strings_and_outlook_encodes_the_link() {
        let to = vec!["a+tag@example.org".to_owned(), "b@example.org".to_owned()];
        let files = [PathBuf::from("a & b.pdf")];
        let plans = through_outlook(Some("outlook.exe".into()), &files, &to);
        let Launch::Run { args, .. } = &plans[0] else {
            panic!()
        };
        assert_eq!(
            args[3],
            "a%2Btag@example.org;b@example.org?subject=a%20%26%20b"
        );
        let mail = Box::new(Mail::new("subject", &files, &to));
        drop(to);
        let m = mail.message();
        assert_eq!(m.nRecipCount, 2);
        assert!(!m.lpRecips.is_null());
        // SAFETY: the two descriptors and their strings are kept alive by mail.
        let recipients = unsafe { std::slice::from_raw_parts(m.lpRecips, 2) };
        for (r, name) in recipients
            .iter()
            .zip(["a+tag@example.org", "b@example.org"])
        {
            assert_eq!(r.ulRecipClass, windows_sys::Win32::System::Mapi::MAPI_TO);
            assert_eq!(read(r.lpszName), name);
            assert_eq!(read(r.lpszAddress), format!("SMTP:{name}"));
        }
    }

    #[test]
    fn outlook_opens_the_message_itself() {
        let exe = PathBuf::from(r"C:\Program Files\Microsoft Office\root\Office16\OUTLOOK.EXE");
        let files = [PathBuf::from(r"D:\Scans\Rechnung März.pdf")];
        let expected = [Launch::Run {
            program: exe.clone(),
            args: vec![
                "/c".into(),
                "ipm.note".into(),
                "/m".into(),
                "?subject=Rechnung%20M%C3%A4rz".into(),
                "/a".into(),
                files[0].clone().into_os_string(),
            ],
            wait: false,
        }];
        assert_eq!(through_outlook(Some(exe), &files, &[]), expected);
        // without Outlook there is no other way
        assert!(through_outlook(None, &files, &[]).is_empty());
    }

    #[test]
    fn the_choice_in_windows_settings_tells_whether_outlook_is_the_mail_program() {
        let chosen = Some("Outlook.URL.mailto.15");
        // what is registered for Simple MAPI can be left over from another program
        for client in [None, Some("Microsoft Outlook"), Some("Windows Live Mail")] {
            assert!(outlook_is_mine(chosen, client), "{client:?}");
        }
        for client in [None, Some("Microsoft Outlook"), Some("eM Client")] {
            assert!(
                !outlook_is_mine(Some("eM Client.Url.mailto"), client),
                "{client:?}"
            );
        }
        // nothing chosen: what is registered counts
        assert!(outlook_is_mine(None, None));
        assert!(outlook_is_mine(None, Some("Microsoft Outlook")));
        assert!(!outlook_is_mine(None, Some("eM Client")));
    }

    /// Seen with a real Outlook: Simple MAPI only shows "Either there is no default mail client …"
    /// while a program long gone is registered for it, also for two files.
    #[test]
    fn a_program_long_gone_is_not_asked() {
        assert!(is_leftover(Some(r"C:\gone\old.dll")));
        let here = std::env::current_exe().unwrap();
        assert!(!is_leftover(here.to_str()));
        // without a path, or found by its name, nothing is known: it is asked
        assert!(!is_leftover(None));
        assert!(!is_leftover(Some("mapi32.dll")));

        // one file goes to Outlook itself; several in one message only Simple MAPI can, if it is
        // Outlook's
        assert!(outlook_first(1, Some("Microsoft Outlook")));
        assert!(!outlook_first(2, Some("Microsoft Outlook")));
        for client in [None, Some("Windows Live Mail")] {
            assert!(outlook_first(1, client) && outlook_first(2, client));
        }
    }

    #[test]
    fn the_message_carries_subject_and_files_and_always_shows_the_mail_window() {
        let files = [
            PathBuf::from(r"D:\Scans\Rechnung März.pdf"),
            PathBuf::from(r"D:\Scans\Beleg.jpg"),
        ];
        let mail = Mail::new("Rechnung März, Beleg", &files, &[]);
        let m = mail.message();
        assert_eq!(read(m.lpszSubject), "Rechnung März, Beleg");
        assert_eq!(m.nFileCount, 2);
        assert_eq!(m.lpFiles.cast_const(), mail.files().as_ptr());
        // no recipients, no text: the user writes and sends the message
        assert_eq!(m.nRecipCount, 0);
        assert!(m.lpRecips.is_null());
        assert!(m.lpszNoteText.is_null());
        assert!(m.lpOriginator.is_null());
        let paths: Vec<String> = mail.files().iter().map(|f| read(f.lpszPathName)).collect();
        let names: Vec<String> = mail.files().iter().map(|f| read(f.lpszFileName)).collect();
        assert_eq!(
            paths,
            [r"D:\Scans\Rechnung März.pdf", r"D:\Scans\Beleg.jpg"]
        );
        assert_eq!(names, ["Rechnung März.pdf", "Beleg.jpg"]);
        assert!(mail.files().iter().all(|f| f.nPosition == NO_POSITION));
        assert_eq!(
            mail.strings(),
            (
                "Rechnung März, Beleg".to_owned(),
                paths.clone(),
                names.clone()
            )
        );
        // the message survives a move (the strings live in their own buffers)
        let moved = Box::new(mail);
        assert_eq!(read(moved.message().lpszSubject), "Rechnung März, Beleg");
        // MAPI_DIALOG: the mail program shows the message; it never goes out by itself
        assert_eq!(FLAGS, MAPI_DIALOG | MAPI_LOGON_UI);
    }
}

mod with_core {
    use std::path::PathBuf;
    use std::sync::Arc;

    use lectoscan_app::after_save::AfterSave;
    use lectoscan_app::core::{AppDirs, Core};
    use lectoscan_app::i18n::t;
    use lectoscan_app::profiles::{Format, SaveTarget};
    use lectoscan_net::Trigger;
    use lectoscan_net::fake::FakeScanner;

    use super::{dir, program};

    const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

    #[test]
    fn a_profile_keeps_its_action_and_only_a_real_program() {
        let base = dir("core-profile");
        let core = Core::new(AppDirs { base: base.clone() });
        let mut p = core.settings().active().cloned().unwrap();
        assert_eq!(p.after_save, AfterSave::Nothing, "nothing by default");
        p.after_save = AfterSave::OpenWith;
        p.open_with = PathBuf::new();
        assert_eq!(core.save_profile(p.clone()), Err(t("after.program_none")));
        p.open_with = base.join("gone.exe");
        assert!(core.save_profile(p.clone()).is_err());
        p.open_with = program(&base);
        let s = core.save_profile(p.clone()).unwrap();
        let stored = s.profiles.iter().find(|q| q.id == p.id).unwrap();
        assert_eq!(stored.after_save, AfterSave::OpenWith);
        assert_eq!(stored.open_with, p.open_with);
        // the other actions need no program
        p.after_save = AfterSave::Print;
        p.open_with = PathBuf::new();
        assert!(core.save_profile(p).is_ok());
        // read back from the file
        let again = Core::new(AppDirs { base: base.clone() }).settings();
        assert!(again.notify_saved, "notifications are on by default");
        drop(base);
    }

    #[test]
    fn settings_of_an_older_version_load_without_actions() {
        let p: lectoscan_app::profiles::Profile =
            serde_json::from_str(r#"{"id":"p1","name":"Dokumente"}"#).unwrap();
        assert_eq!(p.after_save, AfterSave::Nothing);
        assert!(p.open_with.as_os_str().is_empty());
        let s: lectoscan_app::settings::Settings = serde_json::from_str("{}").unwrap();
        assert!(s.notify_saved);
    }

    #[tokio::test]
    async fn what_was_saved_names_its_files_pages_and_profile() {
        let base = dir("core-saved");
        std::fs::write(base.join("identity.json"), IDENTITY).unwrap();
        let (ep, h) = FakeScanner::start().await;
        let core = Arc::new(Core::with_endpoint(AppDirs { base: base.clone() }, ep));
        let mut p = core.settings().active().cloned().unwrap();
        p.name_pattern = "Scan {nr}".into();
        p.ocr = false;
        p.crop = false;
        p.auto_rotate = false;
        p.drop_blank = false;
        p.format = Format::Jpeg;
        p.set_targets(vec![SaveTarget::folder(base.join("out"))]);
        core.save_profile(p.clone()).unwrap();
        h.pages(1);
        core.connect().await;
        let r = core.scan(Trigger::Pc).await;
        assert!(r.error.is_none(), "{:?}", r.error);
        let order: Vec<(u64, u16)> = r.pages.iter().map(|q| (q.id, 0)).collect();
        let saved = core
            .save_parts_as(&order, None, &core.settings().active().cloned().unwrap())
            .await
            .unwrap();
        let doc = &saved.parts[0];
        assert_eq!(doc.pages, order.len());
        assert_eq!(doc.files.len(), order.len(), "one JPEG per page");
        assert!(doc.files.iter().all(|f| f.starts_with(base.join("out"))));
        assert_eq!(doc.path.as_ref(), doc.files.first());
        assert_eq!(doc.profile, p.id);
        drop(base);
    }
}

#[test]
fn addressed_drafts_validate_before_launching() {
    use lectoscan_app::after_save::plan_with_recipients;
    let d = dir("addressed");
    let files = [file(&d, "a b.pdf"), file(&d, "other.jpg")];
    let plan_for =
        |to: &str, os: &Os| plan_with_recipients(AfterSave::Email, &files, Path::new(""), to, os);
    for bad in [
        "missing",
        "a@b",
        "a@.com",
        "a..b@example.org",
        "a@-example.com",
        "-x@example.org",
        "--bcc=a@example.org",
        "a@a.org,,b@b.org",
        "a@@b.org",
        "a@a.org\r\nBcc:x@b.org",
        "\ta@a.org",
        "a@b.org\0",
        "a@b.org?cc=x@b.org",
        "a%0a@b.org",
        "a#bad@example.org",
        "a?bcc@example.org",
        "a@bücher.example/other",
        "a@bücher.example:443",
        "a@bücher.example@other.org",
        "a@example.org;,",
        ";",
        "a\"@b.org",
        "$(id)@b.org",
        &vec!["a@b.org"; 300].join(","),
        &format!("{}@b.org", "x".repeat(65)),
    ] {
        assert_eq!(plan_for(bad, &Os::Windows), Err(t("after.invalid_email")));
    }
    let to = " first+tag@example.org; o'neil!$*=^_~@bücher.example, last@example.org; ";
    let addresses = [
        "first+tag@example.org",
        "o'neil!$*=^_~@xn--bcher-kva.example",
        "last@example.org",
    ];
    let windows = plan_for(to, &Os::Windows).unwrap();
    assert!(matches!(&windows[0],Launch::Mail{recipients,..} if recipients == &addresses));
    let linux = plan_for(to, &unix(true)).unwrap();
    let Launch::Run { args, .. } = &linux[0] else {
        panic!()
    };
    assert_eq!(&args[args.len() - 3..], addresses.map(OsString::from));
    let apple = plan_for(to, &mac(true)).unwrap();
    let Launch::Run {
        program,
        args,
        wait,
    } = &apple[0]
    else {
        panic!()
    };
    assert_eq!(program, Path::new("/usr/bin/osascript"));
    assert!(wait);
    let code = args[1].to_str().unwrap();
    assert!(
        code.contains("make new to recipient")
            && !code.contains("example.org")
            && !code.contains("send ")
    );
    assert!(code.contains("tell content"));
    assert_eq!(args[2], "3");
    assert_eq!(&args[3..6], addresses.map(OsString::from));
    assert_eq!(&args[6..], os_strings(&files));
}
