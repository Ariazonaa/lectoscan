//! Lectoscan for Windows, macOS and Linux: window, notification area (menu bar) and the
//! scanner's button.
//!
//! All scanner work happens in `lectoscan-app`; this file only connects it to Tauri.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod airscan;
mod appearance;
mod automation;
mod continuous;
mod countdown;
#[cfg(feature = "fake")]
mod dev;
mod hotkey;
#[cfg(target_os = "macos")]
mod macos;
mod main_window;
mod notify;
mod page_edit;
mod pdf_text;
mod raw_scans;
mod rescue;
mod review;
mod start;
mod text_models;
mod trash;
#[cfg(target_os = "linux")]
mod tray_host;
mod unsent;
mod updater;
#[cfg(windows)]
mod webview_check;

use std::borrow::Cow;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lectoscan_app::after_save::{self, AfterSave, Launch, Os, Runner as _};
use lectoscan_app::backup::{BackupInfo, ImportOutcome};
use lectoscan_app::core::{
    AppDirs, AutoDoc, Connection, Core, ImportView, NewSecrets, OcrLanguages, PairOutcome, Poll,
    ROLLER_SET_SHEETS, SavedParts, ScanBy, ScanProgress, ScanResult, ScannerFolders, TargetChoice,
    ocr_languages as core_ocr_languages, progress_message, roller_due_soon, save_order,
    targets_text,
};
use lectoscan_app::diag::{self, Environment, Log};
use lectoscan_app::feeder::{self, Collecting};
use lectoscan_app::history;
use lectoscan_app::i18n::{self as texts, t, tf};
use lectoscan_app::legacy::{self, FolderMove, OldInstall};
use lectoscan_app::profiles::{Format, Profile, SaveTarget};
use lectoscan_app::scanner_folders::ScannerFolder;
use lectoscan_app::scansnap_home;
use lectoscan_app::settings::{
    AccentView, AfterButton, Appearance, Language, SanePaper, SaneScanner, Settings,
};
use lectoscan_automation::hub::CanCancel;
use lectoscan_automation::{Event as AutoEvent, Source};
use serde::Serialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
#[cfg(target_os = "linux")]
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_dialog::{DialogExt as _, MessageDialogButtons, MessageDialogKind};

use continuous::{Collect, Next, QuickHold};
use countdown::{Countdown, End};
use main_window::{CloseAction, MainState, Pending, close_action};
use updater::{UpdateInfo, UpdateState};

/// Connection state as the windows show it.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
struct StateView {
    /// `connected`, `profile_missing`, `not_paired`, `not_selected`, `busy`, `not_found`,
    /// `failed`, `searching`.
    state: &'static str,
    /// Short text in the active language.
    text: String,
    /// A scan is running (from the window or the button).
    scanning: bool,
    /// How far the running scan is (`stage`: `scanning`, or `preparing` with `done` and
    /// `total` pages); `None` without a scan.
    progress: Option<ScanProgress>,
    /// The running scan can be cancelled (see [`scan_cancel`]); `None` without one, once the
    /// scanner is done, and for the scan of another device (AirScan).
    cancel: Option<CanCancel>,
    /// The profile's waiting time before a scan counts down; `None` otherwise.
    waiting: Option<Waiting>,
    /// The scanner is busy and ScanSnap Home runs on this PC (Windows only): the window offers
    /// to end it.
    scansnap_home: bool,
    /// A button scan is being saved at once (text recognition can take a moment).
    saving: bool,
    /// What the scanner told about itself; `None` before the first session.
    device: Option<DeviceView>,
    /// "Continue scanning": a document waits for more paper in the `quick` or the `main`
    /// window; `None` otherwise.
    collect: Option<&'static str>,
    /// Another program talks to the scanner too (see `Core::usb_rival`): what to do about it.
    rival: Option<String>,
    rival_program: Option<&'static str>,
    /// A reopened window also knows when the quit button is busy or USB still needs a restart.
    ending: bool,
    usb_restart: bool,
    quit_error: Option<String>,
    /// The last scan was the page on a glass: the Scan button is for the next one.
    glass: bool,
    /// The scanner's feeder reads one side only: the backs need a scan of their own.
    one_side: bool,
    /// The connection state behind `text`, to word it again when the language changes.
    #[serde(skip)]
    conn: Option<Connection>,
}

impl StateView {
    /// Connection checks run without the view lock. Merge activity only under the
    /// lock, immediately before publishing, so a save or a quit cannot roll back.
    fn keep_activity(&mut self, cur: &Self) {
        self.saving = cur.saving;
        self.waiting = cur.waiting;
        self.collect = cur.collect;
        self.ending = cur.ending;
        self.scanning = cur.scanning;
        self.progress = cur.progress;
        self.cancel = cur.cancel;
        if cur.scanning {
            self.text.clone_from(&cur.text);
        }
        self.quit_error = cur.quit_error.clone().filter(|_| {
            self.rival_program == cur.rival_program
                && self.scansnap_home == cur.scansnap_home
                && self.offers_quit(cur.rival_program)
        });
        self.usb_restart = cur.usb_restart && self.state != "connected";
    }

    fn offers_quit(&self, program: Option<&str>) -> bool {
        match program {
            Some(name) => Some(name) == self.rival_program,
            None => self.scansnap_home,
        }
    }

    /// Emit while holding the view lock so older updates cannot arrive after a newer one.
    fn announce(&self, app: &AppHandle) {
        let _ = app.emit("scanner-state", self);
    }
}

/// The countdown before a scan, as the windows show it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
struct Waiting {
    /// Seconds left.
    left: u16,
    /// The small window shows it (a scan by shortcut); the main window shows every countdown.
    quick: bool,
}

/// The scanner as the settings' Scanner card and the roller set reminder show it. Never its
/// serial number or address.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct DeviceView {
    /// The model (`ScanSnap iX1600`): Lectoscan's name for a known one, else as the scanner names
    /// it; empty when it named none.
    model: String,
    /// The model's support has not been tried on a real device yet (iX1500): the card asks for
    /// a report.
    untested: bool,
    /// It tells the profile chosen on its panel; else the Scan button takes the one chosen here.
    panel_choice: bool,
    /// On a USB cable: the status says so.
    usb: bool,
    /// The firmware version; empty when not known.
    firmware: String,
    /// Pages scanned since the scanner was new; `None` until read.
    pages_total: Option<u32>,
    /// Sheets after which the roller set is to be changed.
    roller_sheets: u32,
    /// The roller set is due soon: the main window reminds of it.
    roller_due: bool,
    /// The glass seems dirty: the main window asks to wipe it.
    glass_dirty: bool,
    /// The scanner shows this computer with the app's old name Onyxscan: the card offers to
    /// show it as Lectoscan.
    old_name: bool,
    /// The key of an iX2500 is pinned here: the card offers to forget it (after a reset or
    /// a new scanner).
    pinned: bool,
}

fn device_view(core: &Core) -> Option<DeviceView> {
    let device = core.device();
    let counters = core.counters();
    let known = core.model();
    if device.is_none() && counters.is_none() && known.is_none() {
        return None;
    }
    let (mut model, firmware) = device.map_or_else(Default::default, |d| (d.product, d.revision));
    if let Some(m) = known {
        model = m.name.to_owned();
    }
    let pages_total = counters.map(|c| c.total);
    Some(DeviceView {
        model,
        untested: known.is_some_and(|m| !m.tested),
        panel_choice: known.is_none_or(|m| m.panel_choice),
        usb: known.is_some_and(|m| m.api == lectoscan_proto::model::Api::Usb),
        firmware,
        pages_total,
        roller_sheets: ROLLER_SET_SHEETS,
        roller_due: pages_total.is_some_and(roller_due_soon),
        glass_dirty: core.glass_dirty(),
        old_name: core.shows_old_name(),
        pinned: core.has_pinned_key(),
    })
}

/// What the windows show after saving (one document, or several of a split scan).
#[derive(Debug, Clone, PartialEq, Serialize)]
struct SavedView {
    /// The (first) file on this PC; `None` when the PDF went to Paperless-ngx only.
    path: Option<String>,
    /// Every file on this PC, one per document.
    paths: Vec<String>,
    /// The copies in the profile's other folders (each JPEG page), of every document.
    copies: Vec<String>,
    /// How many documents were saved.
    documents: usize,
    /// Paperless-ngx took the PDF (of a split scan: at least one).
    sent: bool,
    /// The WebDAV server or the S3 storage took the files (of a split scan: at least one document's).
    uploaded: bool,
    /// Sending to Paperless-ngx, the WebDAV server or the S3 storage failed; the PDF is at `path` instead (of a split scan: for at
    /// least one document).
    failed: bool,
    /// A folder among the targets could not be written; the others took the document (the
    /// note says which).
    missed: bool,
    /// The task id and names left out, or why sending failed (active language); one line per
    /// document that has one.
    note: Option<String>,
    /// Every file of every document in the main folder (each JPEG page): what the buttons
    /// after saving hand on.
    files: Vec<String>,
    /// One profile per file, since a split scan can have different recipients.
    file_profiles: Vec<String>,
    /// The pages of all documents, for the question before printing.
    pages: usize,
    /// The id of the profile the (first) document was saved with.
    profile: String,
    /// A profile prints after saving: the window asks first (see [`after_saved`]).
    print: bool,
    /// What that question is about: `print_files` with `print_pages` pages. In the small window also
    /// documents of earlier stacks nobody answered for yet (see [`ToPrint`]).
    print_files: Vec<String>,
    print_pages: usize,
    /// No place took it so far (of a split scan: at least one document): Lectoscan keeps it and
    /// sends it later (see [`unsent`]).
    waiting: bool,
}

impl From<&SavedParts> for SavedView {
    fn from(s: &SavedParts) -> SavedView {
        let paths: Vec<String> = s
            .parts
            .iter()
            .filter_map(|p| p.path.as_ref().map(|p| p.display().to_string()))
            .collect();
        let mut notes: Vec<String> = Vec::new();
        // the windows' title says "Not saved everywhere" already
        for note in s.parts.iter().filter_map(|p| p.window_note()) {
            if !notes.contains(&note) {
                notes.push(note);
            }
        }
        SavedView {
            path: s
                .parts
                .first()
                .and_then(|p| p.path.as_ref())
                .map(|p| p.display().to_string()),
            paths,
            copies: s
                .parts
                .iter()
                .flat_map(|p| &p.copies)
                .map(|p| p.display().to_string())
                .collect(),
            documents: s.parts.len(),
            sent: s.parts.iter().any(|p| p.paperless_task.is_some()),
            uploaded: s
                .parts
                .iter()
                .any(|p| !p.webdav.is_empty() || !p.s3.is_empty()),
            failed: s.parts.iter().any(|p| {
                p.paperless_error.is_some() || p.webdav_error.is_some() || p.s3_error.is_some()
            }),
            missed: s.parts.iter().any(|p| !p.target_errors.is_empty()),
            note: (!notes.is_empty()).then(|| notes.join("\n")),
            files: s
                .parts
                .iter()
                .flat_map(|p| &p.files)
                .map(|p| p.display().to_string())
                .collect(),
            file_profiles: s
                .parts
                .iter()
                .flat_map(|p| std::iter::repeat_n(p.profile.clone(), p.files.len()))
                .collect(),
            pages: s.parts.iter().map(|p| p.pages).sum(),
            profile: s
                .parts
                .first()
                .map(|p| p.profile.clone())
                .unwrap_or_default(),
            print: false,
            print_files: Vec::new(),
            print_pages: 0,
            waiting: s.parts.iter().any(|p| p.nowhere),
        }
    }
}

impl SavedView {
    /// Asks whether to print `docs`, when there are any.
    fn ask_print(&mut self, docs: &[PrintDoc]) {
        self.print = !docs.is_empty();
        self.print_files = docs.iter().flat_map(|d| d.files.clone()).collect();
        self.print_pages = docs.iter().map(|d| d.pages).sum();
    }
}

/// A saved document its profile wants printed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PrintDoc {
    files: Vec<String>,
    pages: usize,
}

/// The documents whose question "print?" nobody answered in the small window yet. The next stack
/// takes its place, and is scanned while the last one is saved: they are asked about together.
#[derive(Debug, Default)]
struct ToPrint(Vec<PrintDoc>);

impl ToPrint {
    /// Adds `docs`; returns all that wait.
    fn add(&mut self, docs: Vec<PrintDoc>) -> &[PrintDoc] {
        self.0.extend(docs);
        &self.0
    }

    /// The question about `files` was answered, either way.
    fn answered(&mut self, files: &[String]) {
        self.0
            .retain(|d| !d.files.iter().all(|f| files.contains(f)));
    }
}

/// What saving from a window did: what was saved and, when a later document of a split scan
/// failed, which pages are done and why the rest is not.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct SaveOutcome {
    saved: SavedView,
    /// The pages saved; with `error` the others stay in the window.
    done: Vec<u64>,
    error: Option<String>,
}

/// What the small window after the Scan button shows.
#[derive(Debug, Clone, Serialize)]
struct QuickView {
    result: ScanResult,
    name: String,
    /// Where the profile saves, in the user's language (its folders by name, Paperless-ngx).
    targets: String,
    /// Name of the profile the scan was made with (its targets, name pattern, format and
    /// processing are used for saving, whatever the main window chooses meanwhile).
    profile: String,
    format: Format,
    /// The profile's text recognition (PDF only).
    ocr: bool,
    /// The profile leaves blank pages out.
    drop_blank: bool,
    /// The profile asks where to save: `offer` are the targets to tick.
    ask: bool,
    offer: Vec<TargetChoice>,
    /// The page counts of the documents saving makes (one entry when the profile does not
    /// split).
    parts: Vec<usize>,
    /// Set when the scan's profile was deleted: saving uses the active one and says so.
    note: Option<String>,
    /// The scan's profile is the automatic one: `docs` are its documents with the profile each
    /// is saved with, `profiles` the ones to choose from instead (id, name, where it saves).
    automatic: bool,
    docs: Vec<AutoDoc>,
    profiles: Vec<(String, String, String)>,
    /// Profiles chosen by hand for documents of the automatic profile: (first page, profile id).
    choices: Vec<(u64, String)>,
    /// What saving did, when the button is set to save directly.
    saved: Option<SavedView>,
    /// "Continue scanning": the pages wait for more paper (see [`set_collect`]); `direct`:
    /// "Finish" saves at once, as the Scan button is set to; `timeout_secs`: after this long
    /// without a new scan the document is finished by itself (0: never).
    collecting: bool,
    direct: bool,
    timeout_secs: u32,
    /// Saving runs: closing the window then must not hand the pages to the main window.
    #[serde(skip)]
    saving: bool,
}

impl QuickView {
    /// Shows the profile `p` the pages are saved with; `gone`: the scan's own was deleted.
    fn show_profile(&mut self, core: &Core, p: &Profile, gone: bool) {
        self.profile = p.name.clone();
        self.targets = targets_text(p);
        self.format = p.format;
        self.ocr = p.ocr;
        self.drop_blank = p.drop_blank;
        self.parts = Vec::new();
        self.ask = p.ask_targets && !p.automatic;
        self.offer = if self.ask {
            core.target_choices(p)
        } else {
            Vec::new()
        };
        self.note = gone.then(|| tf("quick.profile_gone", &[("profile", &p.name)]));
        self.automatic = p.automatic;
    }

    /// The documents of the automatic profile `p` with the profiles chosen by hand, and the
    /// profiles to choose from; nothing for another profile.
    fn show_docs(&mut self, core: &Core, p: &Profile) {
        self.docs = Vec::new();
        self.profiles = Vec::new();
        if !p.automatic {
            return;
        }
        let ids: Vec<u64> = save_order(&self.result.pages, p.drop_blank)
            .iter()
            .map(|(id, _)| *id)
            .collect();
        let s = core.settings();
        self.profiles = choosable(&s);
        self.docs = with_choices(core.auto_docs(p, &ids), &self.choices, &self.profiles);
    }
}

/// The profiles a document of the automatic profile can be saved with (id, name, where it
/// saves): all but the automatic ones.
fn choosable(s: &Settings) -> Vec<(String, String, String)> {
    s.profiles
        .iter()
        .filter(|p| !p.automatic)
        .map(|p| (p.id.clone(), p.name.clone(), targets_text(p)))
        .collect()
}

/// `docs` with the profiles chosen by hand (first page, profile id) that still exist.
fn with_choices(
    mut docs: Vec<AutoDoc>,
    choices: &[(u64, String)],
    profiles: &[(String, String, String)],
) -> Vec<AutoDoc> {
    for d in &mut docs {
        let chosen = choices
            .iter()
            .find(|(first, _)| d.pages.first() == Some(first))
            .and_then(|(_, id)| profiles.iter().find(|(p, _, _)| p == id));
        if let Some((id, name, targets)) = chosen {
            d.profile = id.clone();
            d.profile_name = name.clone();
            d.targets = targets.clone();
        }
    }
    docs
}

struct AppState {
    core: Arc<Core>,
    view: Mutex<StateView>,
    quick: Mutex<Option<QuickView>>,
    main: Mutex<MainState>,
    /// The question before quitting with unsaved pages is open.
    asking_quit: AtomicBool,
    /// "Continue scanning": the document waiting for more paper (see [`set_collect`]).
    collect: Mutex<Option<Collect>>,
    /// The profile's waiting time before a scan (see [`wait_first`]).
    countdown: Countdown,
    /// The small window was asked to close by its own buttons and is not gone yet: a scan
    /// arriving meanwhile gets a new window once it is (see [`close_quick`]).
    quick_closing: AtomicBool,
    /// Small windows built so far: a closed one leaves the pages alone once a newer one exists.
    quick_windows: AtomicU64,
    /// The height the small window's page asked for to show everything, in logical pixels (see
    /// [`quick_fit`]); 0 for a new window.
    quick_content: AtomicU64,
    /// Scans started with the Scan button, by paper or by shortcut: one saved behind (see
    /// [`save_behind`]) shows what became of it only while no newer one took its place.
    scans: AtomicU64,
    /// Scans saved behind or waiting for it.
    behind: AtomicU64,
    /// "Quit" was chosen: what is being saved is finished, nothing new begins.
    quitting: AtomicBool,
    /// See [`ToPrint`].
    to_print: Mutex<ToPrint>,
}

fn state_name(c: &Connection) -> &'static str {
    match c {
        Connection::Connected => "connected",
        Connection::ProfileMissing => "profile_missing",
        Connection::NotPaired => "not_paired",
        Connection::NotSelected => "not_selected",
        Connection::Busy => "busy",
        Connection::NotFound => "not_found",
        Connection::Failed(_) => "failed",
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// ScanSnap Home's folder; builds with the test scanner can point it at a dummy folder.
fn scansnap_home_dir() -> PathBuf {
    #[cfg(feature = "fake")]
    if let Some(dir) = dev::scansnap_home_dir() {
        return dir;
    }
    scansnap_home::default_dir()
}

/// The scan "Cancel" in the windows is for (see [`StateView::cancel`]).
fn can_cancel(app: &AppHandle) -> Option<CanCancel> {
    app.try_state::<automation::AutoState>()?.hub.can_cancel()
}

/// What is said once a scan was asked to end.
fn ending_text(c: CanCancel) -> String {
    t(if c.finish {
        "scan.finishing"
    } else if c.runs_out {
        "scan.runs_out"
    } else {
        "scan.cancelling"
    })
}

/// The status text while a scan runs.
fn scanning_text(cancel: Option<CanCancel>) -> String {
    match cancel {
        Some(c) if c.asked => ending_text(c),
        Some(c) if c.finish => t("scan.between"),
        _ => t("status.scanning"),
    }
}

/// Stores and announces a new connection state (only when it changed).
fn publish(app: &AppHandle, c: &Connection) {
    let st = app.state::<AppState>();
    let (rival_program, rival) = st.core.usb_rival_info().unzip();
    let mut view = StateView {
        state: state_name(c),
        text: st.core.connection_text(c),
        conn: Some(c.clone()),
        rival,
        rival_program,
        glass: st.core.on_glass(),
        one_side: st.core.one_side(),
        device: device_view(&st.core),
        // only looked at while busy or not selected (ScanSnap Home takes the panel's choice when it
        // connects): a few ms for the process list
        scansnap_home: matches!(*c, Connection::Busy | Connection::NotSelected)
            && !scansnap_home::running_in(&scansnap_home_dir()).is_empty(),
        ..StateView::default()
    };
    let mut cur = lock(&st.view);
    if st.core.is_scanning() {
        return;
    }
    view.keep_activity(&cur);
    if *cur != view {
        *cur = view;
        cur.announce(app);
    }
}

fn refresh_rival(app: &AppHandle) {
    let st = app.state::<AppState>();
    let (program, hint) = st.core.usb_rival_info().unzip();
    let mut view = lock(&st.view);
    if view.rival_program != program {
        view.rival_program = program;
        view.rival = hint;
        view.quit_error = None;
        view.announce(app);
    }
}

fn set_scanning(app: &AppHandle, scanning: bool) {
    let st = app.state::<AppState>();
    // Read the counters and process list before taking the lock, so the state of
    // a concurrent repair is never overwritten with a stale snapshot.
    let device = device_view(&st.core);
    let rival = st.core.usb_rival_info().unzip();
    let glass = st.core.on_glass();
    let one_side = st.core.one_side();
    let mut v = lock(&st.view);
    let scanning = scanning || st.core.is_scanning();
    v.scanning = scanning;
    v.device = device;
    (v.rival_program, v.rival) = rival;
    v.glass = glass;
    v.one_side = one_side;
    v.progress = scanning.then_some(ScanProgress::Scanning);
    v.cancel = can_cancel(app).filter(|_| scanning);
    if scanning {
        v.waiting = None;
        v.quit_error = None;
        v.text = scanning_text(v.cancel);
    } else if v.state == "connected" {
        v.text = t("status.ready");
    }
    v.announce(app);
    drop(v);
    refresh_tray_tip(app);
}

/// Shows the countdown before a scan (`None`: it ended without one) in the windows and in the
/// tray icon's tooltip.
fn set_waiting(app: &AppHandle, waiting: Option<Waiting>) {
    {
        let st = app.state::<AppState>();
        let mut v = lock(&st.view);
        if v.waiting == waiting {
            return;
        }
        v.waiting = waiting;
        v.announce(app);
    }
    refresh_tray_tip(app);
}

/// Shows how far the running scan is: in the windows' status and in the tray icon's tooltip.
/// Called from the threads that prepare the pages too.
fn set_progress(app: &AppHandle, p: ScanProgress) {
    let st = app.state::<AppState>();
    {
        let mut v = lock(&st.view);
        if !v.scanning {
            return;
        }
        v.progress = Some(p);
        v.cancel = can_cancel(app);
        v.text = scanning_text(v.cancel);
        v.announce(app);
    }
    refresh_tray_tip(app);
}

/// "Cancel" while a scan runs, for the scan with this number only (see `Hub::cancel`): a click
/// that comes late does nothing.
#[tauri::command]
fn scan_cancel(app: AppHandle, id: u64) {
    if !app.state::<automation::AutoState>().hub.cancel(id) {
        return;
    }
    {
        let st = app.state::<AppState>();
        let mut v = lock(&st.view);
        if !v.scanning {
            return;
        }
        v.cancel = can_cancel(&app);
        v.text = scanning_text(v.cancel);
        v.announce(&app);
    }
    refresh_tray_tip(&app);
}

/// The tray icon's tooltip: what a running scan does or how long until it starts, else a waiting update, else the name.
fn tray_tip(app: &AppHandle) -> String {
    let (progress, waiting, cancel) = {
        let st = app.state::<AppState>();
        let v = lock(&st.view);
        (v.progress, v.waiting, v.cancel)
    };
    if progress.is_some()
        && let Some(c) = cancel.filter(|c| c.asked)
    {
        return tf("tray.busy", &[("status", &ending_text(c))]);
    }
    if let Some(p) = progress {
        return tf("tray.busy", &[("status", &progress_message(p))]);
    }
    if let Some(w) = waiting {
        let status = tf("scan.waiting", &[("n", &w.left.to_string())]);
        return tf("tray.busy", &[("status", &status)]);
    }
    match updater::known(app).version {
        Some(v) => tf("tray.update_available", &[("version", &v)]),
        None => "Lectoscan".to_owned(),
    }
}

fn refresh_tray_tip(app: &AppHandle) {
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(tray_tip(app)));
    }
}

/// Marks saving a button scan at once, for the status line.
fn set_saving(app: &AppHandle, saving: bool) {
    let st = app.state::<AppState>();
    let mut v = lock(&st.view);
    v.saving = saving || st.behind.load(Ordering::SeqCst) > 0;
    v.announce(app);
}

/// Shows the main window, creating it when it is closed (closed it does not exist: see
/// [`main_window`]).
fn show_main(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    macos::dock(app, true);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("Lectoscan")
        .inner_size(1280.0, 840.0)
        .min_inner_size(900.0, 640.0)
        .center()
        .visible(!appearance::unsettled(app));
    match appearance::dress(app, window).build() {
        Ok(w) => {
            appearance::settle(&w);
            let _ = w.show();
            let _ = w.set_focus();
        }
        Err(e) => {
            app.state::<AppState>()
                .core
                .log()
                .error(format!("the main window was not opened: {e}"));
            start::failed(&e.to_string());
        }
    }
}

/// Hands a scan to the main window, now or when it opens.
fn to_main(app: &AppHandle, result: ScanResult) {
    let st = app.state::<AppState>();
    if !result.pages.is_empty() {
        st.core
            .log()
            .info(format!("{} pages to the main window", result.pages.len()));
    }
    let now = lock(&app.state::<AppState>().main).deliver(result);
    if let Some(r) = now {
        let _ = app.emit_to("main", "pages-added", r);
    }
}

/// The small window's width, in logical pixels.
const QUICK_WIDTH: f64 = 460.0;

/// The small window's height: taller while it asks where to save (the targets to tick), a bit
/// taller while it waits for more paper ("Continue scanning"), and as tall as its page asked
/// for to show everything (see [`quick_fit`]).
fn quick_height(app: &AppHandle) -> f64 {
    let st = app.state::<AppState>();
    let asks = lock(&st.quick)
        .as_ref()
        .is_some_and(|q| q.ask && q.saved.is_none());
    let collecting = lock(&st.collect).as_ref().is_some_and(|c| c.quick);
    let base: f64 = if asks { 680.0 } else { 540.0 };
    let base = if collecting { base + 120.0 } else { base };
    base.max(st.quick_content.load(Ordering::SeqCst) as f64)
}

/// Where the small window goes when its inside should be `want` logical pixels tall, at
/// `scale` physical pixels per logical one, with a frame (title bar, borders) `frame` physical
/// pixels tall, its top edge at `top`, on a work area (the screen without the taskbar) from
/// `area_top` that is `area_height` tall (all physical): the inside's height in logical pixels,
/// at most what fits on the work area, and the new top edge if the window has to move up to
/// stay on it.
fn quick_place(
    want: f64,
    scale: f64,
    frame: u32,
    top: i32,
    area_top: i32,
    area_height: u32,
) -> (f64, Option<i32>) {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let room = f64::from(area_height.saturating_sub(frame)) / scale;
    let inner = want.min(room).max(1.0);
    let outer = (inner * scale).round() as i64 + i64::from(frame);
    let bottom = i64::from(area_top) + i64::from(area_height);
    let moved = (i64::from(top) + outer > bottom)
        .then(|| (bottom - outer).max(i64::from(area_top)) as i32)
        .filter(|&t| t != top);
    (inner, moved)
}

/// Makes the small window `height` logical pixels tall inside, at most the height of its
/// screen's work area, moving it up if its bottom edge would leave it.
fn fit_quick(w: &tauri::WebviewWindow, height: f64) {
    let monitor = w.current_monitor().ok().flatten();
    let (Some(m), Ok(outer), Ok(inner), Ok(pos)) =
        (monitor, w.outer_size(), w.inner_size(), w.outer_position())
    else {
        let _ = w.set_size(tauri::LogicalSize::new(QUICK_WIDTH, height));
        return;
    };
    let area = m.work_area();
    let (h, top) = quick_place(
        height,
        m.scale_factor(),
        outer.height.saturating_sub(inner.height),
        pos.y,
        area.position.y,
        area.size.height,
    );
    let _ = w.set_size(tauri::LogicalSize::new(QUICK_WIDTH, h));
    if let Some(y) = top {
        let _ = w.set_position(tauri::PhysicalPosition::new(pos.x, y));
    }
}

/// The small window's page needs `height` logical pixels to show everything (0: another view,
/// the window's own height is enough): the window grows to it, up to the screen's height; the
/// page scrolls its content beyond that and keeps its buttons at the bottom.
#[tauri::command]
fn quick_fit(app: AppHandle, st: State<'_, AppState>, height: f64) {
    let height = if height.is_finite() {
        height.clamp(0.0, 10_000.0)
    } else {
        0.0
    };
    st.quick_content
        .store(height.round() as u64, Ordering::SeqCst);
    if let Some(w) = app.get_webview_window("quick") {
        fit_quick(&w, quick_height(&app));
    }
}

/// The longest a new small window waits hidden for its page to be drawn.
const QUICK_SHOW_LATEST: std::time::Duration = std::time::Duration::from_millis(2500);

/// Shows the small window of `generation` (see [`AppState::quick_windows`]) if it is still
/// hidden.
fn show_quick_now(app: &AppHandle, generation: u64) {
    let st = app.state::<AppState>();
    if st.quick_windows.load(Ordering::SeqCst) != generation {
        return;
    }
    if let Some(w) = app.get_webview_window("quick")
        && !w.is_visible().unwrap_or(true)
    {
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// The small window's page has drawn its first view: the window comes up now.
#[tauri::command]
fn quick_ready(app: AppHandle, st: State<'_, AppState>) {
    show_quick_now(&app, st.quick_windows.load(Ordering::SeqCst));
}

/// Opens (or refreshes) the small window after a button scan.
fn show_quick(app: &AppHandle) {
    let st = app.state::<AppState>();
    if st.quick_closing.load(Ordering::SeqCst) {
        if app.get_webview_window("quick").is_some() {
            // the window is on its way out: a new one opens once it is gone
            return;
        }
        st.quick_closing.store(false, Ordering::SeqCst);
    }
    if let Some(w) = app.get_webview_window("quick") {
        fit_quick(&w, quick_height(app));
        let _ = app.emit_to("quick", "quick-update", ());
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    // a new window: its page asks for more room once drawn
    st.quick_content.store(0, Ordering::SeqCst);
    let height = quick_height(app);
    let window = WebviewWindowBuilder::new(app, "quick", WebviewUrl::App("quick.html".into()))
        .title("Lectoscan")
        .inner_size(QUICK_WIDTH, height)
        .resizable(false)
        .always_on_top(true)
        .center()
        // shown once its page is drawn (quick_ready), not as an empty window while the web view
        // starts
        .visible(false);
    if let Ok(w) = appearance::dress(app, window).build() {
        appearance::settle(&w);
        let handle = app.clone();
        let generation = st.quick_windows.fetch_add(1, Ordering::SeqCst) + 1;
        // the page never said so (a script error): shown anyway
        let late = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(QUICK_SHOW_LATEST).await;
            show_quick_now(&late, generation);
        });
        w.on_window_event(move |e| {
            if let WindowEvent::Destroyed = e {
                let st = handle.state::<AppState>();
                if st.quick_windows.load(Ordering::SeqCst) != generation {
                    // a newer small window shows the pages now
                    return;
                }
                // Closed by its own buttons while a new scan came in (paper put in right after
                // saving): the new pages get a window of their own.
                // The same for a countdown that began meanwhile; closed while it shows one, the
                // window cancels it.
                let own = st.quick_closing.swap(false, Ordering::SeqCst);
                let counting = lock(&st.view).waiting.is_some_and(|w| w.quick);
                if counting && !own {
                    st.countdown.cancel();
                }
                let reopen = own
                    && (counting
                        || lock(&st.quick)
                            .as_ref()
                            .is_some_and(|q| q.saved.is_none() && !q.result.pages.is_empty()));
                if reopen {
                    let handle = handle.clone();
                    tauri::async_runtime::spawn(async move { show_quick(&handle) });
                    return;
                }
                // Closed without a choice: nothing gets lost, the pages go to the main window.
                end_quick_collect(&handle);
                let pending = lock(&handle.state::<AppState>().quick).take();
                if let Some(v) = pending.as_ref().and_then(|q| q.saved.as_ref()) {
                    // closed over the question whether to print: no
                    lock(&st.to_print).answered(&v.print_files);
                }
                if let Some(q) = pending
                    && q.saved.is_none()
                    && !q.saving
                    && !q.result.pages.is_empty()
                {
                    to_main(&handle, q.result);
                    show_main(&handle);
                }
            }
        });
    }
}

/// Closes the small window from its own buttons (see [`AppState::quick_closing`]).
fn close_quick(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("quick") {
        app.state::<AppState>()
            .quick_closing
            .store(true, Ordering::SeqCst);
        if w.close().is_err() {
            app.state::<AppState>()
                .quick_closing
                .store(false, Ordering::SeqCst);
        }
    }
}

/// A button scan starts: the window that will show its pages opens now and shows how far the
/// scan is (the small one waits without pages). Unsaved pages of an earlier button scan in the
/// small window go to the main window, as they would after the scan; while they are being
/// saved the small window stays as it is and the tray tooltip tells the progress. A document
/// collected there with "Continue scanning" stays: the scan's pages may be added to it.
fn show_scan_start(app: &AppHandle, after: AfterButton) {
    if after == AfterButton::MainWindow {
        show_main(app);
        return;
    }
    let st = app.state::<AppState>();
    let mut q = lock(&st.quick);
    if q.as_ref().is_some_and(|old| old.saving) {
        return;
    }
    let collecting = lock(&st.collect).as_ref().is_some_and(|c| c.quick);
    if !collecting
        && let Some(old) = q.take()
        && old.saved.is_none()
    {
        to_main(app, old.result);
    }
    drop(q);
    show_quick(app);
}

/// Tells scripts and Home Assistant (see [`automation`]), when that runs.
fn tell(app: &AppHandle, e: AutoEvent) {
    if let Some(st) = app.try_state::<automation::AutoState>() {
        st.hub.emit(e);
    }
}

/// What starts a scan whose pages go where the Scan button setting says (see [`on_scan`]).
enum How {
    /// The panel's Scan button.
    Button,
    /// Paper put into the feeder (see `Core::poll`).
    Paper,
    /// "Scan more" in the small window: the profile of the document collected there.
    More(String),
    /// The "Scan" keyboard shortcut (see [`hotkey`]): from the PC with the active profile.
    Hotkey,
}

/// The active profile's waiting time before a scan started on this computer, 0 for none: also
/// while another scan runs (this one is refused at once) and while the profile's document waits
/// for more paper ("Continue scanning").
fn wait_secs(st: &AppState) -> u16 {
    let s = st.core.settings();
    let Some(p) = s.active() else {
        return 0;
    };
    let more = lock(&st.collect)
        .as_ref()
        .is_some_and(|c| c.c.profile == p.id);
    if more || st.core.is_scanning() {
        0
    } else {
        p.wait_before_scan()
    }
}

/// Counts the active profile's waiting time down before a scan started in the main window or by
/// shortcut (`hotkey`: the window that will show the pages shows the countdown too). `false`
/// when it was cancelled. The scanner is not used meanwhile: its Scan button and paper put in
/// scan as always, in place of this scan.
async fn wait_first(app: &AppHandle, hotkey: bool) -> bool {
    let st = app.state::<AppState>();
    if st.countdown.press() {
        // one runs already: this press belongs to it
        return false;
    }
    let secs = wait_secs(&st);
    if secs == 0 {
        return true;
    }
    let quick = hotkey && st.core.settings().after_button != AfterButton::MainWindow;
    let show = |left| set_waiting(app, Some(Waiting { left, quick }));
    st.core
        .log()
        .info(format!("scan in {secs} s (the profile's waiting time)"));
    show(secs);
    if quick {
        show_quick(app);
    } else if hotkey {
        show_main(app);
    }
    let go = st.countdown.run(secs, show).await == End::Scan;
    if !go {
        st.core.log().info("the wait before the scan was cancelled");
        set_waiting(app, None);
    }
    go
}

/// The panel's Scan button was pressed, paper was put into the feeder or "Scan more" was
/// chosen: scan, then do what the settings say. A profile that continues scanning collects the
/// pages until "Finish" (see [`collect_scan`]).
async fn on_scan(app: &AppHandle, how: How) {
    let core = app.state::<AppState>().core.clone();
    if app.state::<AppState>().quitting.load(Ordering::SeqCst) {
        return;
    }
    let number = app.state::<AppState>().scans.fetch_add(1, Ordering::SeqCst) + 1;
    let source = match how {
        How::Paper => Source::Paper,
        How::Button | How::More(_) => Source::Button,
        How::Hotkey => Source::App,
    };
    // it takes the place of a scan still counting down
    app.state::<AppState>().countdown.cancel();
    let running = app.state::<automation::AutoState>().hub.cancellable();
    let running = Arc::new(running);
    set_scanning(app, true);
    show_scan_start(app, core.settings().after_button);
    let before = core.settings().profile;
    let handle = app.clone();
    let named = core.clone();
    let fixed = match &how {
        How::More(id) => Some(id.clone()),
        How::Button | How::Paper | How::Hotkey => None,
    };
    // the profile chosen on the panel is the active one by then
    let started = move || AutoEvent::ScanStarted {
        profile: {
            let s = named.settings();
            match &fixed {
                Some(id) => s.profiles.iter().find(|p| p.id == *id),
                None => s.active(),
            }
            .map(|p| p.name.clone())
            .unwrap_or_default()
        },
        source,
    };
    let told = Arc::new(AtomicBool::new(false));
    let (fed, start, tell_it) = (running.clone(), started.clone(), told.clone());
    let progress = move |p| {
        if matches!(p, ScanProgress::Preparing { .. }) {
            fed.over();
        }
        set_progress(&handle, p);
        tell(
            &handle,
            match p {
                // once more after a wait for another sheet: it is the same scan
                ScanProgress::Scanning if tell_it.swap(true, Ordering::SeqCst) => return,
                ScanProgress::Scanning => start(),
                ScanProgress::Between => return,
                ScanProgress::Preparing { done, total } => AutoEvent::Page { done, total },
            },
        );
    };
    let by = match &how {
        How::Button => ScanBy::Button,
        How::Paper => ScanBy::Paper,
        How::Hotkey => ScanBy::Pc,
        How::More(id) => ScanBy::Profile(id.clone()),
    };
    let result = match core.scan_until(by, running.stop(), progress).await {
        Some(r) => r,
        None => ScanResult {
            pages: Vec::new(),
            error: Some(t("profiles.gone")),
            profile: match how {
                How::More(id) => id,
                How::Button | How::Paper | How::Hotkey => String::new(),
            },
            cancelled: false,
        },
    };
    running.over();
    set_scanning(app, false);
    // the profile the scan was made with, even when the main window chose another one
    // meanwhile; the active one only when it was deleted
    let (profile, gone) = core.bound_profile(&result.profile);
    if let Some(e) = result.error.clone() {
        tell(
            app,
            AutoEvent::ScanFailed {
                profile: profile.name.clone(),
                source,
                message: e,
            },
        );
    }
    let pages = result.pages.len();
    let s = core.settings();
    if s.profile != before {
        // the scan took the profile chosen on the scanner's panel: the profile bar follows
        let _ = app.emit("settings-changed", &s);
    }
    if result.cancelled && pages == 0 {
        if !told.load(Ordering::SeqCst) {
            tell(app, started());
        }
        cancelled_empty(app, s.after_button);
        tell(
            app,
            AutoEvent::ScanFinished {
                profile: profile.name,
                source,
                pages,
                documents: 0,
            },
        );
        return;
    }
    let open = lock(&app.state::<AppState>().collect)
        .as_ref()
        .map(|c| c.c.profile.clone());
    let documents = match continuous::next(open.as_deref(), &profile, pages) {
        Next::Normal if saves_behind(&s, &result) => {
            set_collect(app, None);
            let work = save_behind(app, profile, gone, result, source, number);
            core.while_watching(work).await;
            // told when it is saved
            return;
        }
        Next::Normal => {
            set_collect(app, None);
            let shown = show_scan(app, result, s.after_button, &profile, gone);
            core.while_watching(shown).await
        }
        next => {
            collect_scan(
                app,
                result,
                s.after_button,
                &profile,
                gone,
                next == Next::Add,
            );
            0
        }
    };
    tell(
        app,
        AutoEvent::ScanFinished {
            profile: profile.name,
            source,
            pages,
            documents,
        },
    );
}

/// A scan was cancelled before it brought a page: the windows show again what they did before. The
/// small window closes when that was nothing; a document collected there waits on for more paper.
fn cancelled_empty(app: &AppHandle, after: AfterButton) {
    let st = app.state::<AppState>();
    if let Some(c) = lock(&st.collect).as_mut() {
        c.c.more(Instant::now());
    }
    if after == AfterButton::MainWindow {
        return;
    }
    let saving = lock(&st.quick).as_ref().map(|q| q.saving);
    match saving {
        // it shows the saving all along
        Some(true) => {}
        Some(false) => show_quick(app),
        None => {
            close_quick(app);
            // pages it held before this scan went there (see `show_scan_start`)
            if lock(&st.main).has_pages() && app.get_webview_window("main").is_none() {
                show_main(app);
            }
        }
    }
}

/// Whether a scan's pages are saved behind the next scan: the Scan button saves right away and
/// nobody is asked anything before. Whether to print is asked after saving (see [`ToPrint`]).
fn saves_behind(s: &Settings, result: &ScanResult) -> bool {
    s.after_button == AfterButton::SaveDirectly
        && result.error.is_none()
        && !result.pages.is_empty()
}

/// Saves a scan's pages with `profile` while the next stack is scanned already: in the order of
/// the scans, returning as soon as there is room (see `Hub::behind`). Then the small window shows
/// what became of it, unless a newer scan (`number`) has it: what was saved is then told by the
/// notification and the list only, and pages that could not be saved go to the main window.
async fn save_behind(
    app: &AppHandle,
    profile: Profile,
    gone: bool,
    result: ScanResult,
    source: Source,
    number: u64,
) {
    app.state::<AppState>()
        .behind
        .fetch_add(1, Ordering::SeqCst);
    set_saving(app, true);
    let hub = app.state::<automation::AutoState>().hub.clone();
    let app = app.clone();
    let work = move || async move {
        let st = app.state::<AppState>();
        let core = st.core.clone();
        let pages = result.pages.len();
        let counted = Behind(&app);
        let (result, saved, documents) = save_direct(&app, &core, &profile, result).await;
        drop(counted);
        if st.quitting.load(Ordering::SeqCst) && !result.pages.is_empty() {
            // no window any more: "Quit" throws away only what the user was asked about
            let ids: Vec<u64> = result.pages.iter().map(|p| p.id).collect();
            // those not on the disk either (it is full) end with Lectoscan
            let lost = core.leave_for_rescue(&ids);
            if !lost.is_empty() {
                core.log()
                    .error(format!("quit: {} pages could be saved nowhere", lost.len()));
            }
        } else if st.scans.load(Ordering::SeqCst) == number {
            show_quick_result(&app, quick_view(&core, result, &profile, gone, saved));
        } else if !result.pages.is_empty() {
            core.log()
                .warn("a scan saved behind the next one failed: its pages go to the main window");
            to_main(&app, result);
            show_main(&app);
        }
        tell(
            &app,
            AutoEvent::ScanFinished {
                profile: profile.name,
                source,
                pages,
                documents,
            },
        );
    };
    hub.behind(work).await;
}

/// Counts a scan that is saved behind until it is over, however that ends.
struct Behind<'a>(&'a AppHandle);

impl Drop for Behind<'_> {
    fn drop(&mut self) {
        let st = self.0.state::<AppState>();
        st.behind.fetch_sub(1, Ordering::SeqCst);
        set_saving(self.0, false);
    }
}

/// Shows a scan's pages where the Scan button setting says, or saves them right away; returns
/// how many documents were saved.
async fn show_scan(
    app: &AppHandle,
    result: ScanResult,
    after: AfterButton,
    profile: &Profile,
    gone: bool,
) -> usize {
    if after == AfterButton::MainWindow {
        to_main(app, result);
        show_main(app);
        return 0;
    }
    let core = app.state::<AppState>().core.clone();
    let (result, saved, documents) =
        if after == AfterButton::SaveDirectly && result.error.is_none() && !result.pages.is_empty()
        {
            save_in_turn(app, &core, profile, result).await
        } else {
            (result, None, 0)
        };
    show_quick_result(app, quick_view(&core, result, profile, gone, saved));
    documents
}

/// Puts `view` into the small window's place; returns the pages that have to go to the main
/// window: the earlier ones not saved yet, or the new ones while the earlier ones are being saved
/// (that window stays as it is, or the new pages would pass for saved).
fn put_quick(q: &mut Option<QuickView>, view: QuickView) -> Option<ScanResult> {
    if q.as_ref().is_some_and(|old| old.saving) {
        return view.saved.is_none().then_some(view.result);
    }
    let old = q.replace(view);
    old.filter(|old| old.saved.is_none()).map(|old| old.result)
}

/// Shows a scan's pages, or what saving them did, in the small window.
fn show_quick_result(app: &AppHandle, view: QuickView) {
    let quiet = quiet_saved(app, &view);
    // A second button scan while the small window is open: keep the earlier pages too.
    {
        let st = app.state::<AppState>();
        let mut q = lock(&st.quick);
        let saving = q.as_ref().is_some_and(|old| old.saving);
        let rest = put_quick(&mut q, view);
        if quiet && !saving {
            q.take();
        }
        drop(q);
        if let Some(rest) = rest {
            to_main(app, rest);
            if saving {
                show_main(app);
            }
        }
        if saving {
            return;
        }
    }
    if quiet {
        // a minimised small window still waiting for the scan has nothing to show
        close_quick(app);
    } else {
        show_quick(app);
    }
}

/// Saved right away while no window is in view (the small one was closed during the scan, or
/// a collected document finished by itself): the notification told, nothing waits, so the
/// small window stays closed. Not when printing is to be asked.
fn quiet_saved(app: &AppHandle, view: &QuickView) -> bool {
    app.state::<AppState>().core.settings().notify_saved
        && view.result.error.is_none()
        // of a document that is nowhere yet the notification does not tell
        && view.saved.as_ref().is_some_and(|v| !v.print && !v.waiting)
        && !window_in_view(app)
}

/// [`save_direct`] once the scans before are saved (see [`save_behind`]).
async fn save_in_turn(
    app: &AppHandle,
    core: &Core,
    profile: &Profile,
    result: ScanResult,
) -> (ScanResult, Option<SavedView>, usize) {
    let mut turn = app.state::<automation::AutoState>().hub.turn();
    turn.come().await;
    save_direct(app, core, profile, result).await
}

/// Saves a scan's pages at once with `profile` (the Scan button saves right away): blank back
/// sides stay out, as in the windows, and the stack is split as the profile says. Returns the
/// pages left (those not saved when a later document failed, with its error), what was saved
/// and how many documents.
async fn save_direct(
    app: &AppHandle,
    core: &Core,
    profile: &Profile,
    mut result: ScanResult,
) -> (ScanResult, Option<SavedView>, usize) {
    let order = save_order(&result.pages, profile.drop_blank);
    set_saving(app, true);
    let saved_to = core.save_parts_as(&order, None, profile).await;
    set_saving(app, false);
    let documents = saved_to
        .as_ref()
        .map_or(0, |done| done.parts.iter().filter(|p| !p.nowhere).count());
    let mut saved = None;
    match saved_to {
        Ok(done) if done.error.is_none() => {
            let ids: Vec<u64> = result.pages.iter().map(|p| p.id).collect();
            core.discard(&ids);
            let mut view = SavedView::from(&done);
            view.ask_print(&print_later(app, after_saved(app, &done)));
            saved = Some(view);
        }
        // a later document failed: the small window keeps the unsaved ones
        Ok(done) => {
            print_later(app, after_saved(app, &done));
            core.discard(&done.done);
            result.pages.retain(|p| !done.done.contains(&p.id));
            result.error = done.error;
        }
        Err(e) => result.error = Some(e),
    }
    (result, saved, documents)
}

/// The small window's view of a scan's pages with the profile they are saved with.
fn quick_view(
    core: &Core,
    result: ScanResult,
    profile: &Profile,
    gone: bool,
    saved: Option<SavedView>,
) -> QuickView {
    // from the scan's first page, unless the pages were saved already
    let ids: Vec<u64> = result.pages.iter().map(|p| p.id).collect();
    let mut view = QuickView {
        name: core.suggested_name_for(profile, &ids),
        targets: String::new(),
        profile: String::new(),
        format: profile.format,
        ocr: profile.ocr,
        drop_blank: profile.drop_blank,
        ask: false,
        offer: Vec::new(),
        parts: Vec::new(),
        note: None,
        automatic: false,
        docs: Vec::new(),
        profiles: Vec::new(),
        choices: Vec::new(),
        result,
        saved,
        saving: false,
        collecting: false,
        direct: false,
        timeout_secs: 0,
    };
    view.show_profile(core, profile, gone);
    view.parts = quick_parts(core, &view.result, profile);
    if view.saved.is_none() {
        view.show_docs(core, profile);
    }
    view
}

/// "Continue scanning": adds a scan's pages to the document being collected (`add`) or starts
/// one with them, in the small window (both small-window settings of the Scan button; nothing
/// is saved before "Finish") or in the main window.
fn collect_scan(
    app: &AppHandle,
    result: ScanResult,
    after: AfterButton,
    profile: &Profile,
    gone: bool,
    add: bool,
) {
    let st = app.state::<AppState>();
    let core = st.core.clone();
    let now = Instant::now();
    // while the small window saves an earlier document it stays as it is
    let quick =
        after != AfterButton::MainWindow && !lock(&st.quick).as_ref().is_some_and(|q| q.saving);
    let pages = result.pages.len();
    if quick {
        let mut q = lock(&st.quick);
        let same = add
            && q.as_ref().is_some_and(|v| {
                v.saved.is_none() && !v.saving && v.result.profile == result.profile
            });
        match q.as_mut() {
            Some(v) if same => {
                feeder::append(&mut v.result, result);
                v.parts = quick_parts(&core, &v.result, profile);
                v.show_docs(&core, profile);
            }
            _ => {
                let view = quick_view(&core, result, profile, gone, None);
                if let Some(rest) = put_quick(&mut q, view) {
                    to_main(app, rest);
                }
            }
        }
    } else {
        to_main(app, result);
    }
    let c = match lock(&st.collect).clone() {
        Some(mut c) if add && c.quick == quick => {
            c.c.more(now);
            c
        }
        _ => Collect {
            c: Collecting::new(&profile.id, now),
            quick,
            direct: after == AfterButton::SaveDirectly,
        },
    };
    core.log().info(format!(
        "continue scanning: {pages} pages added, waiting for more paper in the {} window",
        if quick { "small" } else { "main" }
    ));
    set_collect(app, Some(c));
    if quick {
        show_quick(app);
    } else {
        show_main(app);
    }
}

/// Stores the document collected with "Continue scanning" (or none) and tells the windows.
fn set_collect(app: &AppHandle, c: Option<Collect>) {
    let st = app.state::<AppState>();
    let place = c.as_ref().map(|c| if c.quick { "quick" } else { "main" });
    *lock(&st.collect) = c;
    {
        let mut v = lock(&st.view);
        if v.collect == place {
            return;
        }
        v.collect = place;
        v.announce(app);
    }
}

/// Ends the document collected in the small window, if there is one (its pages were saved,
/// discarded or handed to the main window).
fn end_quick_collect(app: &AppHandle) {
    let collecting = lock(&app.state::<AppState>().collect)
        .as_ref()
        .is_some_and(|c| c.quick);
    if collecting {
        set_collect(app, None);
    }
}

/// "Finish" for the document collected in the small window when the Scan button saves right
/// away: saves it now, as one document.
async fn finish_direct(app: &AppHandle) {
    end_quick_collect(app);
    let st = app.state::<AppState>();
    let result = {
        let mut q = lock(&st.quick);
        let Some(v) = q.as_mut().filter(|v| v.saved.is_none() && !v.saving) else {
            return;
        };
        v.saving = true;
        v.result.clone()
    };
    let core = st.core.clone();
    let (profile, _) = core.bound_profile(&result.profile);
    let first = result.pages.first().map(|p| p.id);
    let mut result = result;
    // the document is complete: a message of one of its scans (an empty feeder) is not its own
    result.error = None;
    let (result, saved, _) = if result.pages.is_empty() {
        (result, None, 0)
    } else {
        save_in_turn(app, &core, &profile, result).await
    };
    // what the profile does after saving ran in save_direct, once for the whole document
    let quiet = {
        let mut q = lock(&st.quick);
        match q
            .as_mut()
            .filter(|v| v.result.pages.first().map(|p| p.id) == first)
        {
            Some(v) => {
                v.saving = false;
                v.result = result;
                v.saved = saved;
                let quiet = quiet_saved(app, v);
                if quiet {
                    q.take();
                }
                quiet
            }
            None => {
                // closed meanwhile
                drop(q);
                if saved.is_none() && !result.pages.is_empty() {
                    to_main(app, result);
                    show_main(app);
                }
                return;
            }
        }
    };
    if quiet {
        close_quick(app);
    } else {
        show_quick(app);
    }
}

/// Finishes the document collected with "Continue scanning" once no new scan came for the
/// timeout in the settings: the small window saves it (at once when the Scan button saves right
/// away, else as its Save button does, with the name shown there). In the main window the
/// pages stay for checking; only the wait ends.
async fn collect_timer(app: AppHandle) {
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let st = app.state::<AppState>();
        if st.core.is_scanning() {
            continue;
        }
        let timeout = feeder::continue_timeout(&st.core.settings());
        let due = lock(&st.collect)
            .clone()
            .filter(|c| c.c.due(Instant::now(), timeout));
        let Some(c) = due else {
            continue;
        };
        st.core
            .log()
            .info("continue scanning: no new scan in time, the document is finished");
        if !c.quick {
            set_collect(&app, None);
        } else if c.direct {
            finish_direct(&app).await;
        } else {
            set_collect(&app, None);
            let _ = app.emit_to("quick", "quick-finish", ());
        }
    }
}

/// The "Scan" keyboard shortcut was pressed: scans with the active profile, the pages go where
/// the Scan button setting says (also with the window hidden). A press while a scan runs starts
/// nothing; one during the wait before a scan starts it at once.
fn on_hotkey(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let keys = app.state::<hotkey::HotkeyState>();
        let core = app.state::<AppState>().core.clone();
        if app.state::<AppState>().countdown.press() {
            return;
        }
        if !keys.start() {
            return;
        }
        if core.is_scanning() {
            core.log()
                .info("scan shortcut pressed while a scan runs: nothing started");
        } else {
            core.log().info("scan shortcut pressed");
            if wait_first(&app, true).await {
                on_scan(&app, How::Hotkey).await;
            }
        }
        keys.done();
    });
}

/// Registers the scan shortcut the settings ask for (see [`hotkey::apply`]).
fn apply_hotkey(app: &AppHandle) -> hotkey::HotkeyView {
    let core = app.state::<AppState>().core.clone();
    hotkey::apply(app, &core.settings(), core.log())
}

/// What the settings show about the scan shortcut.
#[tauri::command]
fn hotkey_status(st: State<'_, hotkey::HotkeyState>) -> hotkey::HotkeyView {
    st.view()
}

/// While the shortcut's field is being typed in (`pause`), the shortcut is not registered, so
/// pressing it there records it instead of starting a scan; afterwards it is registered again.
#[tauri::command]
fn hotkey_pause(app: AppHandle, pause: bool) -> hotkey::HotkeyView {
    app.state::<hotkey::HotkeyState>().pause(pause);
    apply_hotkey(&app)
}

/// Paper was put into the feeder: scans with the active profile when it scans as soon as paper
/// is in, unless the windows hold pages it must not be mixed with (see
/// [`continuous::paper_blocked`]).
async fn on_paper(app: &AppHandle) {
    let st = app.state::<AppState>();
    let Some(profile) = st.core.paper_profile() else {
        return;
    };
    let why = {
        let collecting = lock(&st.collect).as_ref().map(|c| c.c.profile.clone());
        let q = lock(&st.quick);
        let hold = q.as_ref().map(|v| QuickHold {
            profile: &v.result.profile,
            unsaved: v.saved.is_none() && !v.result.pages.is_empty(),
            saving: v.saving,
        });
        continuous::paper_blocked(&profile.id, hold, collecting.as_deref())
    };
    if let Some(why) = why {
        st.core
            .log()
            .info(format!("paper in the feeder, not scanning: {why}"));
        return;
    }
    on_scan(app, How::Paper).await;
}

/// Keeps the connection up and watches the Scan button and the feeder.
async fn watch(app: AppHandle) {
    let core = app.state::<AppState>().core.clone();
    let quitting = || app.state::<AppState>().quitting.load(Ordering::SeqCst);
    while !quitting() {
        let c = core.connect().await;
        // a scan started from elsewhere meanwhile (AirScan, a script) shows its own state
        while core.is_scanning() {
            tokio::time::sleep(lectoscan_net::DEFAULT_POLL).await;
        }
        publish(&app, &c);
        // with the profile missing the session stays and is polled, so a change on the panel
        // (other user, profile written) is noticed at the next connect
        if !matches!(c, Connection::Connected | Connection::ProfileMissing) {
            // the scanner looks quickly now (see Core::connect): a short pause notices it soon
            // after it wakes up
            let pause = 2;
            tokio::time::sleep(Duration::from_secs(pause)).await;
            continue;
        }
        while !quitting() {
            match core.poll().await {
                Ok(Poll::Button) => on_scan(&app, How::Button).await,
                Ok(Poll::Paper) => on_paper(&app).await,
                Ok(Poll::Idle) => {
                    // A connected scanner can stay in this loop indefinitely. Notice
                    // when the program that refused to quit has since gone away.
                    if lock(&app.state::<AppState>().view).quit_error.is_some() {
                        refresh_rival(&app);
                    }
                    // profiles changed or a new session: bring the scanner's panel in line
                    // (writing closes the session; the next poll then connects again)
                    core.sync_panel().await;
                    tokio::time::sleep(core.poll_pause()).await;
                }
                Err(_) => break,
            }
        }
    }
}

// ---- commands for the windows -------------------------------------------------------------

#[tauri::command]
fn status(st: State<'_, AppState>) -> StateView {
    lock(&st.view).clone()
}

/// Whether the window can go straight to scanning: this computer is paired, or a scanner is
/// plugged in over USB, which needs no setup.
#[tauri::command]
async fn is_set_up(st: State<'_, AppState>) -> Result<bool, String> {
    // asks every USB device: not on the main thread, where that would hold up the windows
    raw_scans::blocking(&st.core, Core::is_set_up).await
}

/// Scans for the main window. The pages reach it like a button scan's (see [`to_main`]), not as
/// the answer: a window closed or reloaded during the scan would drop the answer, and the pages
/// would stay held without anyone showing them. This way the reopened window gets them.
#[tauri::command]
async fn scan(app: AppHandle, st: State<'_, AppState>) -> Result<(), String> {
    if !wait_first(&app, false).await {
        return Ok(());
    }
    let running = app.state::<automation::AutoState>().hub.cancellable();
    let running = Arc::new(running);
    set_scanning(&app, true);
    let (handle, fed) = (app.clone(), running.clone());
    let progress = move |p| {
        if matches!(p, ScanProgress::Preparing { .. }) {
            fed.over();
        }
        set_progress(&handle, p);
    };
    let r = st
        .core
        .scan_until(ScanBy::Pc, running.stop(), progress)
        .await;
    running.over();
    set_scanning(&app, false);
    let Some(r) = r else { return Ok(()) };
    // "Continue scanning" in the main window: its Scan button adds more paper too
    let more = {
        let mut c = lock(&st.collect);
        match c.as_mut() {
            Some(c) if !c.quick && c.c.profile == r.profile => {
                c.c.more(Instant::now());
                true
            }
            _ => false,
        }
    };
    if more {
        st.core
            .log()
            .info("continue scanning: pages added in the main window");
    }
    to_main(&app, r);
    Ok(())
}

/// Sorts the backs of a stack in behind its fronts; `None` when they do not fit together.
#[tauri::command]
fn pair_backs(st: State<'_, AppState>, fronts: Vec<u64>, backs: Vec<u64>) -> Option<Vec<u64>> {
    st.core.pair_backs(&fronts, &backs)
}

/// During the wait before a scan: starts it at once (`start`) or cancels it.
#[tauri::command]
fn scan_wait(st: State<'_, AppState>, start: bool) {
    if start {
        st.countdown.press();
    } else {
        st.countdown.cancel();
    }
}

/// "Scan more" in the small window: scans with the profile of the document collected there
/// ("Continue scanning") and adds the pages to it.
#[tauri::command]
async fn quick_more(app: AppHandle) -> Result<(), String> {
    let id = lock(&app.state::<AppState>().collect)
        .as_ref()
        .filter(|c| c.quick)
        .map(|c| c.c.profile.clone());
    if let Some(id) = id {
        on_scan(&app, How::More(id)).await;
    }
    Ok(())
}

/// "Finish" in the small window when the Scan button saves right away: saves the document
/// collected there now.
#[tauri::command]
async fn quick_finish(app: AppHandle) -> Result<(), String> {
    finish_direct(&app).await;
    Ok(())
}

/// The main window saved its pages or chose "Finish": the document collected there ("Continue
/// scanning") is done.
#[tauri::command]
fn collect_end(app: AppHandle) {
    let in_main = lock(&app.state::<AppState>().collect)
        .as_ref()
        .is_some_and(|c| !c.quick);
    if in_main {
        set_collect(&app, None);
    }
}

/// Saves the main window's pages, split into documents as the active profile says: into the
/// `targets` ticked when the profile asks where to save, else into its targets with `folder`
/// (chosen in the window) as the main folder. An error when nothing was saved; when a later
/// document failed, the answer names the pages saved. They are done with here, the window may be
/// closed by now; when all is saved so are the pages `left_out`.
#[tauri::command]
async fn save_pdf(
    app: AppHandle,
    order: Vec<(u64, u16)>,
    name: String,
    folder: Option<String>,
    choices: Option<Vec<(u64, String)>>,
    targets: Option<Vec<SaveTarget>>,
    left_out: Vec<u64>,
) -> Result<SaveOutcome, String> {
    let st = app.state::<AppState>();
    // as shown now: the Scan button can choose another profile while this waits
    let settings = st.core.settings();
    let active = settings.active().cloned();
    // in the order of the scans, and "Quit" waits for it
    let mut turn = app.state::<automation::AutoState>().hub.turn();
    turn.come().await;
    let folder = folder.filter(|f| !f.trim().is_empty());
    let saved = match (active, targets, folder) {
        // each document of the automatic profile goes where its own profile says
        (Some(auto), _, _) if auto.automatic => {
            st.core
                .save_auto(&order, auto, &choices.unwrap_or_default())
                .await
        }
        (Some(p), Some(targets), _) if p.ask_targets => {
            st.core
                .save_parts_to(&order, Some(&name), &p, &targets)
                .await
        }
        (_, _, folder) => {
            let folder = folder.as_deref().map(std::path::Path::new);
            st.core
                .save_parts_with(&settings, &order, Some(&name), folder)
                .await
        }
    }?;
    let mut view = SavedView::from(&saved);
    view.ask_print(&after_saved(&app, &saved));
    let mut gone = saved.done.clone();
    if saved.error.is_none() {
        gone.extend(order.iter().map(|(id, _)| *id));
        gone.extend(left_out);
    }
    st.core.discard(&gone);
    let empty = {
        let mut main = lock(&st.main);
        main.saved(&gone);
        !main.has_pages()
    };
    if saved.error.is_none() && empty {
        // the window may be closed and not say so
        collect_end(app.clone());
    }
    let _ = app.emit_to("main", "pages-saved", &gone);
    Ok(SaveOutcome {
        saved: view,
        done: saved.done,
        error: saved.error,
    })
}

/// The targets to tick before saving with the active profile, when it asks where to save (see
/// [`Core::target_choices`]); empty when it does not ask.
#[tauri::command]
fn target_choices(st: State<'_, AppState>) -> Vec<TargetChoice> {
    match st.core.settings().active() {
        Some(p) if p.ask_targets => st.core.target_choices(p),
        _ => Vec::new(),
    }
}

/// The page counts of the documents the main window's `pages` (in their order, without those
/// left out) become with the active profile; one entry when it does not split.
#[tauri::command]
fn part_sizes(st: State<'_, AppState>, pages: Vec<u64>) -> Vec<usize> {
    st.core.part_sizes(&pages)
}

/// The documents of the main window's `pages` (in their order, without those left out) with
/// the active profile when it is the automatic one, each with what it was recognised as and the
/// profile it is saved with; empty for another profile.
#[tauri::command]
fn auto_docs(st: State<'_, AppState>, pages: Vec<u64>) -> Vec<AutoDoc> {
    let s = st.core.settings();
    match s.active().filter(|p| p.automatic) {
        Some(auto) => st.core.auto_docs(auto, &pages),
        None => Vec::new(),
    }
}

/// The printable separator sheet (`docs/separator-sheet.pdf`, with the QR code
/// `LECTOSCAN-SPLIT` and a short explanation in German and English).
const SEPARATOR_SHEET: &[u8] = include_bytes!("../../../../docs/separator-sheet.pdf");

/// Opens the separator sheet in the system's PDF viewer, for printing: written to the temporary
/// folder first (or opened from there when a viewer holds it already).
#[tauri::command]
fn separator_sheet() -> Result<(), String> {
    let path = std::env::temp_dir().join("lectoscan-separator-sheet.pdf");
    let same = std::fs::read(&path).is_ok_and(|b| b == SEPARATOR_SHEET);
    if !same {
        std::fs::write(&path, SEPARATOR_SHEET)
            .map_err(|e| tf("error.separator_sheet", &[("error", &e.to_string())]))?;
    }
    open_path(&path.display().to_string());
    Ok(())
}

/// The page counts of the documents the small window's pages become with `profile`.
fn quick_parts(core: &Core, result: &ScanResult, profile: &Profile) -> Vec<usize> {
    let ids: Vec<u64> = save_order(&result.pages, profile.drop_blank)
        .iter()
        .map(|(id, _)| *id)
        .collect();
    core.part_sizes_for(profile, &ids)
}

#[tauri::command]
fn discard(st: State<'_, AppState>, ids: Vec<u64>) {
    st.core.discard(&ids);
}

/// The file name for the main window's `pages` (in their order), from the active profile's
/// pattern and, for its document placeholders, the text of the scan's first page.
#[tauri::command]
fn suggested_name(st: State<'_, AppState>, pages: Option<Vec<u64>>) -> String {
    st.core.suggested_name(pages.as_deref().unwrap_or_default())
}

#[tauri::command]
fn settings_get(st: State<'_, AppState>) -> Settings {
    st.core.settings()
}

#[tauri::command]
fn settings_set(app: AppHandle, st: State<'_, AppState>, settings: Settings) -> Result<(), String> {
    let want = settings.autostart;
    let language = settings.language;
    let before = st.core.settings();
    let (looks, accent) = (settings.appearance, settings.accent.clone());
    st.core.set_settings(settings)?;
    // before the language, which reloads the windows
    if looks != before.appearance {
        appearance::apply(&app, looks);
    }
    if accent != before.accent {
        appearance::apply_accent(&app, &accent);
    }
    apply_language(&app, language);
    // a conflict shows next to the shortcut in the settings, it does not undo the saving
    apply_hotkey(&app);
    set_autostart(&app, want)
}

/// A theme offered in the settings.
#[derive(Serialize)]
struct AppearanceView {
    id: &'static str,
    /// In the active language.
    name: String,
}

/// The themes to choose from, in the order offered.
#[tauri::command]
fn appearances() -> Vec<AppearanceView> {
    Appearance::ALL
        .iter()
        .map(|a| AppearanceView {
            id: a.id(),
            name: a.title(),
        })
        .collect()
}

/// The accent colours to choose from.
#[tauri::command]
fn accents() -> Vec<AccentView> {
    lectoscan_app::settings::accents()
}

/// Makes the profile `id` the active one; returns the settings.
#[tauri::command]
fn profile_select(st: State<'_, AppState>, id: String) -> Result<Settings, String> {
    st.core.select_profile(&id)
}

/// Stores a profile (a new one when its id is empty or unknown) and, if given, its new PDF
/// password, Paperless-ngx token, WebDAV password and S3 secret key (into the system's credential store, never the settings);
/// returns the settings. Off the main thread: the credential store may take a moment (or ask to
/// be unlocked).
#[tauri::command]
async fn profile_save(
    st: State<'_, AppState>,
    profile: Profile,
    password: Option<String>,
    token: Option<String>,
    webdav_password: Option<String>,
    s3_secret: Option<String>,
) -> Result<Settings, String> {
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        core.save_profile_all(
            profile,
            &NewSecrets {
                password: password.as_deref(),
                token: token.as_deref(),
                webdav_password: webdav_password.as_deref(),
                s3_secret: s3_secret.as_deref(),
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Whether a Paperless-ngx token is stored for the profile `id` (the editor shows "unchanged").
#[tauri::command]
async fn profile_has_token(st: State<'_, AppState>, id: String) -> Result<bool, String> {
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.has_paperless_token(&id))
        .await
        .map_err(|e| e.to_string())?
}

/// Whether a WebDAV password is stored for the profile `id` (the editor shows "unchanged").
#[tauri::command]
async fn profile_has_webdav_password(st: State<'_, AppState>, id: String) -> Result<bool, String> {
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.has_webdav_password(&id))
        .await
        .map_err(|e| e.to_string())?
}

/// Checks a WebDAV address, user and folder with `password`, or without one the password stored
/// for the profile `id`; returns what to show.
#[tauri::command]
async fn webdav_check(
    st: State<'_, AppState>,
    url: String,
    user: String,
    folder: String,
    password: Option<String>,
    id: String,
) -> Result<String, String> {
    st.core
        .check_webdav(&url, &user, &folder, password.as_deref(), &id)
        .await
}

/// Whether an S3 secret key is stored for the profile `id` (the editor shows "unchanged").
#[tauri::command]
async fn profile_has_s3_secret(st: State<'_, AppState>, id: String) -> Result<bool, String> {
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.has_s3_secret(&id))
        .await
        .map_err(|e| e.to_string())?
}

/// Checks the S3 storage `place` with `secret`, or without one the secret key stored for the
/// profile `id`; returns what to show.
#[tauri::command]
async fn s3_check(
    st: State<'_, AppState>,
    place: lectoscan_app::s3::Place,
    secret: Option<String>,
    id: String,
) -> Result<String, String> {
    st.core.check_s3(&place, secret.as_deref(), &id).await
}

/// Checks a Paperless-ngx address with `token`, or without one the token stored for the
/// profile `id`; returns what to show.
#[tauri::command]
async fn paperless_check(
    st: State<'_, AppState>,
    url: String,
    token: Option<String>,
    id: String,
) -> Result<String, String> {
    st.core.check_paperless(&url, token.as_deref(), &id).await
}

/// Whether a PDF password is stored for the profile `id` (the editor shows "unchanged").
#[tauri::command]
async fn profile_has_password(st: State<'_, AppState>, id: String) -> Result<bool, String> {
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.has_pdf_password(&id))
        .await
        .map_err(|e| e.to_string())?
}

/// Deletes a profile (never the last one) and its PDF password; returns the settings.
#[tauri::command]
async fn profile_delete(st: State<'_, AppState>, id: String) -> Result<Settings, String> {
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.delete_profile(&id))
        .await
        .map_err(|e| e.to_string())?
}

/// Moves a profile one place up or down; returns the settings.
#[tauri::command]
fn profile_move(st: State<'_, AppState>, id: String, up: bool) -> Result<Settings, String> {
    st.core.move_profile(&id, up)
}

/// ScanSnap Home's profiles with what differs (read only, ScanSnap Home's files stay as they are).
#[tauri::command]
async fn import_read(st: State<'_, AppState>) -> Result<Vec<ImportView>, String> {
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.read_scansnap_profiles())
        .await
        .map_err(|e| e.to_string())?
}

/// Takes over the confirmed profiles: replacing all or adding to them; returns the settings.
#[tauri::command]
fn import_apply(
    st: State<'_, AppState>,
    profiles: Vec<Profile>,
    replace: bool,
) -> Result<Settings, String> {
    st.core.apply_import(profiles, replace)
}

/// The text recognition's installed languages, and the wanted ones it cannot read (Windows: no
/// OCR language pack): the settings offer the installed ones and say how to add the others.
#[tauri::command]
async fn ocr_languages() -> OcrLanguages {
    let list = tauri::async_runtime::spawn_blocking(core_ocr_languages)
        .await
        .unwrap_or_else(|_| OcrLanguages {
            system: "missing",
            installed: Vec::new(),
            missing: Vec::new(),
        });
    #[cfg(feature = "fake")]
    let list = match dev::ocr_missing() {
        Some(missing) => OcrLanguages { missing, ..list },
        None => list,
    };
    list
}

/// The window texts in the active language.
#[derive(Serialize)]
struct I18nView {
    /// `de` or `en`.
    lang: &'static str,
    /// Every text by key, this system's wording (see `lectoscan_app::i18n::PLATFORM`).
    strings: serde_json::Map<String, serde_json::Value>,
    /// `windows`, `mac` or `linux`: the windows write keyboard shortcuts the system's way.
    platform: &'static str,
}

#[tauri::command]
fn i18n() -> I18nView {
    let lang = texts::language();
    I18nView {
        lang: lang.code(),
        strings: texts::strings(lang),
        platform: texts::PLATFORM.unwrap_or("windows"),
    }
}

/// The tray menu's items, kept to word them again when the language changes.
struct TrayMenu {
    /// The whole menu, for the test driver to read back (`dev_tray_texts`).
    #[cfg(feature = "fake")]
    menu: Menu<tauri::Wry>,
    open: MenuItem<tauri::Wry>,
    scan: MenuItem<tauri::Wry>,
    /// The last documents saved (see [`refresh_tray_recent`]).
    recent: Submenu<tauri::Wry>,
    quit: MenuItem<tauri::Wry>,
}

/// Switches to the language `choice` stands for, if that is another one than now: the tray menu,
/// its tooltip and the status text follow, and the open windows reload (`language-changed`).
fn apply_language(app: &AppHandle, choice: Language) {
    let lang = choice.resolve();
    if lang == texts::language() {
        return;
    }
    texts::set_language(lang);
    #[cfg(target_os = "macos")]
    macos::set_menu(app);
    if let Some(menu) = app.try_state::<TrayMenu>() {
        let _ = menu.open.set_text(t("tray.open"));
        let _ = menu.scan.set_text(t("tray.scan"));
        let _ = menu.quit.set_text(t("tray.quit"));
    }
    refresh_tray_recent(app);
    refresh_tray_tip(app);
    let st = app.state::<AppState>();
    let rival = st.core.usb_rival_info().unzip();
    let mut v = lock(&st.view);
    (v.rival_program, v.rival) = rival;
    v.text = if v.scanning {
        scanning_text(v.cancel)
    } else {
        match &v.conn {
            Some(c) => st.core.connection_text(c),
            None => t("status.searching"),
        }
    };
    v.announce(app);
    drop(v);
    let _ = app.emit("language-changed", lang.code());
}

/// Whether this build may change the system's autostart entry. Builds with the test scanner run
/// next to the installed Lectoscan and share the entry's name: they must never add or remove it
/// (a test build once removed the real installation's entry this way).
const TOUCHES_AUTOSTART: bool = !cfg!(feature = "fake");

/// Whether the system starts Lectoscan (macOS asks its LaunchAgent directly, see [`set_autostart`]).
#[cfg(not(target_os = "macos"))]
fn autostart_enabled(app: &AppHandle) -> Result<bool, String> {
    #[cfg(windows)]
    let auto = launcher(&app.package_info().name)?;
    #[cfg(not(windows))]
    if flatpak_id().is_some() {
        let auto = launcher(&app.package_info().name)?;
        return Ok(auto.is_enabled().unwrap_or(false));
    }
    #[cfg(not(windows))]
    let auto = app.autolaunch();
    auto.is_enabled()
        .map_err(|e| tf("error.autostart", &[("error", &e.to_string())]))
}

/// macOS: the LaunchAgent `app.lectoscan.desktop` (see `lectoscan_app::launch_agent`).
#[cfg(target_os = "macos")]
fn mac_agent(app: &AppHandle) -> Result<lectoscan_app::launch_agent::LaunchAgent, String> {
    let exe =
        std::env::current_exe().map_err(|e| tf("error.autostart", &[("error", &e.to_string())]))?;
    lectoscan_app::launch_agent::LaunchAgent::for_app(
        &app.config().identifier,
        exe,
        &[AUTOSTART_ARG],
    )
    .ok_or_else(|| tf("error.autostart", &[("error", "no home folder")]))
}

/// The app's ID when it runs from a Flatpak: its paths mean nothing outside the sandbox then.
#[cfg(not(target_os = "macos"))]
fn flatpak_id() -> Option<String> {
    let sandbox = cfg!(target_os = "linux") && std::path::Path::new(updater::FLATPAK).exists();
    std::env::var("FLATPAK_ID").ok().filter(|_| sandbox)
}

/// Turns starting with the system on or off.
fn set_autostart(app: &AppHandle, want: bool) -> Result<(), String> {
    if !TOUCHES_AUTOSTART {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        use lectoscan_app::legacy::AutostartEntry as _;
        let agent = mac_agent(app)?;
        if agent.present().unwrap_or(false) != want {
            let r = if want { agent.add() } else { agent.remove() };
            r.map_err(|e| tf("error.autostart", &[("error", &e)]))?;
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        #[cfg(windows)]
        let auto = launcher(&app.package_info().name)?;
        #[cfg(not(windows))]
        if flatpak_id().is_some() {
            let own = launcher(&app.package_info().name)?;
            if own.is_enabled().unwrap_or(false) != want {
                let r = if want { own.enable() } else { own.disable() };
                r.map_err(|e| tf("error.autostart", &[("error", &e.to_string())]))?;
            }
            return Ok(());
        }
        #[cfg(not(windows))]
        let auto = app.autolaunch();
        if auto.is_enabled().unwrap_or(false) != want {
            let r = if want { auto.enable() } else { auto.disable() };
            r.map_err(|e| tf("error.autostart", &[("error", &e.to_string())]))?;
        }
        Ok(())
    }
}

/// The autostart entry named `name` for this program. Windows: for the current user only. The
/// plugin writes to the machine-wide Run key whenever Lectoscan has admin rights (seen in
/// Windows Sandbox); that entry would start a per-user installation for every user and outlive
/// the uninstaller, which removes only the current user's entry. Linux: the desktop file
/// `~/.config/autostart/<name>.desktop`, as the plugin names it; from a Flatpak it starts that.
#[cfg(not(target_os = "macos"))]
fn launcher(name: &str) -> Result<auto_launch::AutoLaunch, String> {
    let (program, args) = match flatpak_id() {
        // the program is written in quotes, so its arguments must not be part of it
        Some(id) => (
            "flatpak".into(),
            vec!["run".into(), id, AUTOSTART_ARG.into()],
        ),
        None => {
            let exe = std::env::current_exe()
                .map_err(|e| tf("error.autostart", &[("error", &e.to_string())]))?;
            (exe.display().to_string(), vec![AUTOSTART_ARG.to_string()])
        }
    };
    let mut b = auto_launch::AutoLaunchBuilder::new();
    b.set_app_name(name).set_app_path(&program).set_args(&args);
    #[cfg(windows)]
    b.set_windows_enable_mode(auto_launch::WindowsEnableMode::CurrentUser);
    b.build()
        .map_err(|e| tf("error.autostart", &[("error", &e.to_string())]))
}

/// The autostart entry of the app's old name Onyxscan.
#[cfg(not(target_os = "macos"))]
struct OldEntry(auto_launch::AutoLaunch);

#[cfg(not(target_os = "macos"))]
impl legacy::AutostartEntry for OldEntry {
    fn present(&self) -> Result<bool, String> {
        self.0.is_enabled().map_err(|e| e.to_string())
    }
    fn add(&self) -> Result<(), String> {
        self.0.enable().map_err(|e| e.to_string())
    }
    fn remove(&self) -> Result<(), String> {
        self.0.disable().map_err(|e| e.to_string())
    }
}

/// Lectoscan's own autostart entry.
#[cfg(not(target_os = "macos"))]
struct OwnEntry<'a>(&'a AppHandle);

#[cfg(not(target_os = "macos"))]
impl legacy::AutostartEntry for OwnEntry<'_> {
    fn present(&self) -> Result<bool, String> {
        autostart_enabled(self.0)
    }
    fn add(&self) -> Result<(), String> {
        set_autostart(self.0, true)
    }
    fn remove(&self) -> Result<(), String> {
        set_autostart(self.0, false)
    }
}

/// Removes the autostart entry of the old name Onyxscan, which would start the old app, and
/// adds Lectoscan's own when the user wants to start with the system. Never in builds with the
/// test scanner (see [`TOUCHES_AUTOSTART`]).
fn move_old_autostart(app: &AppHandle, log: &Log, want: bool) {
    if !TOUCHES_AUTOSTART {
        return;
    }
    // macOS never had the old name; its entry of 0.1.3 (`Lectoscan.plist`) gets the app's label
    #[cfg(target_os = "macos")]
    {
        let _ = want;
        match mac_agent(app).and_then(|a| lectoscan_app::launch_agent::migrate(&a)) {
            Ok(true) => {
                log.info("autostart: the login item of 0.1.3 replaced by app.lectoscan.desktop")
            }
            Ok(false) => {}
            Err(e) => log.warn(format!(
                "autostart: the login item of 0.1.3 not replaced: {e}"
            )),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let moved = launcher(legacy::OLD_NAME)
            .and_then(|old| legacy::move_autostart(&OldEntry(old), &OwnEntry(app), want));
        match moved {
            Ok(true) => log.info("autostart: the entry of the old name Onyxscan removed"),
            Ok(false) => {}
            Err(e) => log.warn(format!(
                "autostart: the entry of the old name not moved: {e}"
            )),
        }
    }
}

/// The app under its old name, Onyxscan, if it is still installed: the settings offer to
/// uninstall it (Windows) or name its package (Linux).
#[tauri::command]
fn old_install() -> Option<OldInstall> {
    legacy::find_old_install()
}

/// Starts the uninstaller of the old Onyxscan, only on the user's click in the settings.
#[tauri::command]
fn old_uninstall(st: State<'_, AppState>) -> Result<(), String> {
    let uninstaller = legacy::find_old_install()
        .and_then(|o| o.uninstaller)
        .ok_or_else(|| t("settings.old.gone"))?;
    std::process::Command::new(&uninstaller)
        .spawn()
        .map_err(|e| tf("settings.old.failed", &[("error", &e.to_string())]))?;
    st.core
        .log()
        .info("the uninstaller of the old Onyxscan started");
    Ok(())
}

/// Shows this computer as Lectoscan on the scanner instead of the old name Onyxscan (the button
/// in the Scanner card), then connects again.
#[tauri::command]
async fn panel_rename(app: AppHandle, st: State<'_, AppState>) -> Result<StateView, String> {
    st.core.rename_on_panel().await?;
    let c = st.core.connect().await;
    publish(&app, &c);
    Ok(lock(&st.view).clone())
}

/// Marks a start by the system's autostart: Lectoscan then waits in the notification area.
const AUTOSTART_ARG: &str = "--autostart";

#[tauri::command]
fn scanner_ip(st: State<'_, AppState>) -> String {
    st.core
        .scanner_ip()
        .map(|ip| ip.to_string())
        .unwrap_or_default()
}

/// The scanners of other makers for the settings card (in the network; Linux: SANE too).
#[derive(Serialize)]
struct SaneView {
    /// This system can have them.
    supported: bool,
    /// The one in use; `None`: a ScanSnap.
    chosen: Option<SaneScanner>,
    paper: SanePaper,
}

#[tauri::command]
fn sane_view(st: State<'_, AppState>) -> SaneView {
    let s = st.core.settings();
    SaneView {
        // through the network on every system
        supported: true,
        chosen: s.sane,
        paper: s.sane_paper,
    }
}

/// Looks for scanners of other makers in the network and through SANE; takes seconds.
#[tauri::command]
async fn sane_search() -> Result<Vec<SaneScanner>, String> {
    lectoscan_app::core::sane_scanners().await
}

/// The network scanner at the address typed, for the list.
#[tauri::command]
async fn sane_at(address: String) -> Result<SaneScanner, String> {
    lectoscan_app::core::network_scanner_at(&address).await
}

/// Uses a scanner from the list, or a ScanSnap again (`None`), and connects to it.
#[tauri::command]
async fn sane_choose(
    app: AppHandle,
    st: State<'_, AppState>,
    scanner: Option<SaneScanner>,
) -> Result<StateView, String> {
    st.core.choose_sane(scanner).await?;
    let c = st.core.connect().await;
    publish(&app, &c);
    Ok(lock(&st.view).clone())
}

#[tauri::command]
async fn sane_paper(st: State<'_, AppState>, paper: SanePaper) -> Result<(), String> {
    st.core.set_sane_paper(paper).await
}

/// Sets (or clears, when empty) the scanner address and reconnects.
#[tauri::command]
async fn set_scanner_ip(st: State<'_, AppState>, ip: String) -> Result<(), String> {
    let ip = match ip.trim() {
        "" => None,
        ip => Some(
            ip.parse()
                .map_err(|_| tf("error.not_ipv4", &[("ip", ip)]))?,
        ),
    };
    st.core.set_address(ip)?;
    st.core.shutdown().await;
    Ok(())
}

/// The choice of the scanner for the settings (see [`lectoscan_app::settings::UseScanner`]).
#[derive(Serialize)]
struct ScannerChoice {
    chosen: String,
    /// Plugged in now.
    usb: Vec<&'static str>,
}

#[tauri::command]
async fn scanner_choice(st: State<'_, AppState>) -> Result<ScannerChoice, String> {
    let core = st.core.clone();
    // looking at the USB ports may take a moment
    let usb = tauri::async_runtime::spawn_blocking(move || core.usb_names());
    Ok(ScannerChoice {
        chosen: st.core.settings().use_scanner,
        usb: usb.await.map_err(|e| e.to_string())?,
    })
}

/// Uses another scanner (`ip`: the one at this address) and connects to it.
#[tauri::command]
async fn choose_scanner(
    app: AppHandle,
    st: State<'_, AppState>,
    choice: String,
    ip: Option<Ipv4Addr>,
) -> Result<StateView, String> {
    st.core.choose_scanner(&choice, ip).await?;
    let c = st.core.connect().await;
    publish(&app, &c);
    Ok(lock(&st.view).clone())
}

/// Drops the session and connects again; returns the result.
#[tauri::command]
async fn test_connection(app: AppHandle, st: State<'_, AppState>) -> Result<StateView, String> {
    st.core.shutdown().await;
    let c = st.core.connect().await;
    publish(&app, &c);
    Ok(lock(&st.view).clone())
}

/// Quit only the program offered, then reconnect even if one of its processes refused.
#[tauri::command]
async fn end_scansnap_home(
    app: AppHandle,
    st: State<'_, AppState>,
    program: Option<String>,
) -> Result<StateView, String> {
    let Some(_guard) = st.core.try_scanner_repair() else {
        return Ok(lock(&st.view).clone());
    };
    let manager = program.as_deref() == Some(scansnap_home::MANAGER_NAME);
    {
        let mut view = lock(&st.view);
        if view.scanning || view.waiting.is_some() || !view.offers_quit(program.as_deref()) {
            return Ok(view.clone());
        }
        view.ending = true;
        view.quit_error = None;
        view.announce(&app);
    }
    let dir = scansnap_home_dir();
    let ended = tauri::async_runtime::spawn_blocking(move || {
        if manager {
            scansnap_home::end_manager_in(&dir)
        } else {
            scansnap_home::end_in(&dir)
        }
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    st.core.forget_usb_rival();
    if program.is_some() {
        refresh_rival(&app);
    }
    st.core.shutdown().await;
    let mut c = st.core.connect().await;
    for _ in 0..5 {
        if c != Connection::Busy {
            break;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
        c = st.core.connect().await;
    }
    st.core.forget_usb_rival();
    publish(&app, &c);
    // A monitor can restart while the scanner reconnects, after the termination loop.
    let ended = ended.and_then(|_| {
        if let Some(name) = program.as_deref()
            && st
                .core
                .usb_rival_info()
                .is_some_and(|(current, _)| current == name)
        {
            let names: Vec<_> = scansnap_home::rivals()
                .into_iter()
                .filter(|file| scansnap_home::rival_name(file) == name)
                .collect();
            if !names.is_empty() {
                return Err(tf(
                    "ssh.restarts",
                    &[("program", name), ("programs", &names.join(", "))],
                ));
            }
        }
        Ok(())
    });
    let mut view = lock(&st.view);
    view.ending = false;
    view.quit_error = ended.err().filter(|_| view.offers_quit(program.as_deref()));
    view.usb_restart = program.is_some() && view.state != "connected";
    view.announce(&app);
    Ok(view.clone())
}

/// A scanner that answered the search but that Lectoscan cannot use yet.
#[derive(Serialize)]
struct OtherScanner {
    ip: String,
    /// Product name, empty for an unknown reply.
    model: String,
    /// The reply's tag, e.g. `VENS`.
    tag: String,
}

/// Result of the search in the settings: scanners to connect to, and the others.
#[derive(Serialize)]
struct SearchResult {
    found: Vec<String>,
    /// The model of each address in `found`, in the same order.
    found_models: Vec<String>,
    other: Vec<OtherScanner>,
}

#[tauri::command]
async fn search(st: State<'_, AppState>) -> Result<SearchResult, String> {
    let (found, other): (Vec<_>, Vec<_>) = st
        .core
        .search_all()
        .await
        .into_iter()
        .partition(|f| f.supported());
    Ok(SearchResult {
        found: found.iter().map(|f| f.ip.to_string()).collect(),
        found_models: found
            .iter()
            .map(|f| {
                f.reply.known_model().map_or_else(
                    || f.reply.model.clone().unwrap_or_default(),
                    |m| m.name.to_owned(),
                )
            })
            .collect(),
        other: other
            .into_iter()
            .map(|f| OtherScanner {
                ip: f.ip.to_string(),
                tag: f.reply.tag_text(),
                model: f.reply.model.unwrap_or_default(),
            })
            .collect(),
    })
}

#[tauri::command]
async fn pair(st: State<'_, AppState>) -> Result<PairOutcome, String> {
    st.core.pair().await
}

/// Whether pairing needs a confirmation on the scanner's touch panel (iX2500): the setup says so
/// before it starts.
#[tauri::command]
async fn pair_needs_panel(st: State<'_, AppState>) -> Result<bool, String> {
    Ok(st.core.pairing_needs_panel().await)
}

/// Which kind of scanner the setup talks to, for its first step's text: `panel` (a user of its
/// own on the touch panel), `vens_new` (iX1300) or `vens_old` (iX500, iX100, iX110).
#[tauri::command]
async fn setup_kind(st: State<'_, AppState>) -> Result<&'static str, String> {
    Ok(st.core.setup_kind().await)
}

/// Whether the scanner (an iX500, iX100 or iX110) refused its Wi-Fi password at the last try:
/// the setup then asks for it.
/// The shared folders the scanner saves to by itself.
#[tauri::command]
fn scanner_folders(st: State<'_, AppState>) -> ScannerFolders {
    st.core.scanner_folders()
}

/// Adds or changes one; an empty password keeps the stored one.
#[tauri::command]
fn scanner_folder_save(
    st: State<'_, AppState>,
    folder: ScannerFolder,
    password: Option<String>,
) -> Result<ScannerFolders, String> {
    st.core.save_scanner_folder(folder, password.as_deref())
}

#[tauri::command]
fn scanner_folder_delete(st: State<'_, AppState>, id: String) -> Result<ScannerFolders, String> {
    st.core.delete_scanner_folder(&id)
}

#[tauri::command]
fn scanner_password_wanted(st: State<'_, AppState>) -> bool {
    st.core.scanner_password_wanted()
}

/// Keeps the Wi-Fi password the user entered for an iX500, iX100 or iX110 in the system's
/// credential store; empty goes back to the factory password.
#[tauri::command]
fn scanner_password_set(st: State<'_, AppState>, password: String) -> Result<(), String> {
    st.core.set_scanner_password(&password)
}

/// Forgets the pinned key and approval of the iX2500 (the user's click after a reset or a new
/// scanner); then pairing pins the key it sees.
#[tauri::command]
async fn forget_certificate(app: AppHandle, st: State<'_, AppState>) -> Result<StateView, String> {
    st.core.forget_pinned_key().await?;
    let c = st.core.connect().await;
    publish(&app, &c);
    Ok(lock(&st.view).clone())
}

/// A path handed in by the test driver: only builds with the `fake` feature take it, because
/// file dialogs cannot be clicked headless. Other builds always ask.
fn test_path(path: Option<String>) -> Option<std::path::PathBuf> {
    #[cfg(feature = "fake")]
    {
        path.filter(|p| !p.is_empty()).map(Into::into)
    }
    #[cfg(not(feature = "fake"))]
    {
        let _ = path;
        None
    }
}

/// Asks where to store the backup (identity, settings, scanner address) and writes it.
/// `None` if the dialog was cancelled.
#[tauri::command]
async fn backup_save(
    app: AppHandle,
    st: State<'_, AppState>,
    path: Option<String>,
) -> Result<Option<String>, String> {
    let path = match test_path(path) {
        Some(p) => p,
        None => {
            let picked = app
                .dialog()
                .file()
                .set_title(t("dialog.backup_save"))
                .set_file_name(t("dialog.backup_file_name"))
                .add_filter(t("dialog.backup_filter"), &["json"])
                .blocking_save_file();
            let Some(file) = picked else { return Ok(None) };
            file.into_path().map_err(|e| e.to_string())?
        }
    };
    st.core.export_backup(&path)?;
    Ok(Some(path.display().to_string()))
}

/// A backup file picked by the user and what importing it would do.
#[derive(Serialize)]
struct BackupPick {
    path: String,
    info: BackupInfo,
}

/// Asks for a backup (or an older identity file) and reads it. `None` if cancelled.
#[tauri::command]
async fn backup_pick(
    app: AppHandle,
    st: State<'_, AppState>,
    path: Option<String>,
) -> Result<Option<BackupPick>, String> {
    let path = match test_path(path) {
        Some(p) => p,
        None => {
            let picked = app
                .dialog()
                .file()
                .set_title(t("dialog.backup_pick"))
                .add_filter(t("dialog.backup_filter"), &["json"])
                .blocking_pick_file();
            let Some(file) = picked else { return Ok(None) };
            file.into_path().map_err(|e| e.to_string())?
        }
    };
    let info = st.core.read_backup(&path)?;
    Ok(Some(BackupPick {
        path: path.display().to_string(),
        info,
    }))
}

/// Settings and replacement of a paired identity are confirmed separately in the window.
#[tauri::command]
async fn backup_import(
    app: AppHandle,
    st: State<'_, AppState>,
    path: String,
    replace_settings: bool,
    replace_identity: Option<bool>,
) -> Result<ImportOutcome, String> {
    let path = std::path::Path::new(&path);
    let done = if replace_identity == Some(true) {
        st.core
            .import_backup_replacing_identity(path, replace_settings)
            .await?
    } else {
        st.core.import_backup(path, replace_settings)?
    };
    if done.settings_replaced {
        let s = st.core.settings();
        appearance::apply(&app, s.appearance);
        appearance::apply_accent(&app, &s.accent);
        apply_language(&app, s.language);
        apply_hotkey(&app);
        let _ = automation::apply(&app).await;
        airscan::apply(&app).await;
        set_autostart(&app, s.autostart)?;
    }
    if done.scanner_set && replace_identity != Some(true) {
        // connect again with the address from the backup
        st.core.shutdown().await;
    }
    Ok(done)
}

/// The web view the windows run in, for the diagnostics.
fn webview_name() -> Option<String> {
    let v = tauri::webview_version().ok()?;
    let engine = if cfg!(windows) {
        "WebView2"
    } else if cfg!(target_os = "macos") {
        "WebKit"
    } else {
        "WebKitGTK"
    };
    Some(format!("{engine} {v}"))
}

/// Asks where to store the diagnostics (version, system, scanner, settings without folders
/// and identity, the redacted log) and writes them. `None` if the dialog was cancelled.
#[tauri::command]
async fn diag_save(
    app: AppHandle,
    st: State<'_, AppState>,
    path: Option<String>,
) -> Result<Option<String>, String> {
    let path = match test_path(path) {
        Some(p) => p,
        None => {
            let picked = app
                .dialog()
                .file()
                .set_title(t("dialog.diag_save"))
                .set_file_name(tf("dialog.diag_file_name", &[("date", &diag::today())]))
                .add_filter(t("dialog.diag_filter"), &["txt"])
                .blocking_save_file();
            let Some(file) = picked else { return Ok(None) };
            file.into_path().map_err(|e| e.to_string())?
        }
    };
    let env = Environment {
        os: diag::os_description(),
        webview: webview_name(),
    };
    let text = st.core.diagnostics(&env);
    std::fs::write(&path, text)
        .map_err(|e| tf("diag.not_written", &[("error", &e.to_string())]))?;
    st.core.log().info("diagnostics saved");
    Ok(Some(path.display().to_string()))
}

/// Asks for a folder. `None` if cancelled.
#[tauri::command]
async fn pick_folder(app: AppHandle) -> Result<Option<String>, String> {
    let picked = app
        .dialog()
        .file()
        .set_title(t("dialog.pick_folder"))
        .blocking_pick_folder();
    Ok(picked
        .and_then(|f| f.into_path().ok())
        .map(|p| p.display().to_string()))
}

/// The small window's pages with the profile they are saved with, as it stands now (it may have
/// been edited or deleted since the scan).
#[tauri::command]
fn quick_get(st: State<'_, AppState>) -> Option<QuickView> {
    let mut q = lock(&st.quick).clone()?;
    if q.saved.is_none() {
        let (p, gone) = st.core.bound_profile(&q.result.profile);
        q.show_profile(&st.core, &p, gone);
        q.parts = quick_parts(&st.core, &q.result, &p);
        q.show_docs(&st.core, &p);
        if let Some(c) = lock(&st.collect).as_ref().filter(|c| c.quick) {
            q.collecting = true;
            q.direct = c.direct;
            q.timeout_secs = st.core.settings().continue_timeout_secs;
        }
    }
    Some(q)
}

/// Chooses the profile `profile` for the small window's document of the automatic profile that
/// starts with the page `first`; returns the window's view.
#[tauri::command]
fn quick_choose(st: State<'_, AppState>, first: u64, profile: String) -> Option<QuickView> {
    {
        let mut q = lock(&st.quick);
        let view = q.as_mut()?;
        view.choices.retain(|(f, _)| *f != first);
        view.choices.push((first, profile));
    }
    quick_get(st)
}

/// What the small window's save did, and why with another profile than the scan's, if so.
#[derive(Serialize)]
struct QuickSaved {
    saved: SavedView,
    note: Option<String>,
}

/// Saves the pages of the small window with the profile of their scan: its targets (or the
/// `targets` ticked, when it asks where to save), name pattern, format and processing (without
/// blank pages, if so set), split into documents as it says. When that profile was deleted,
/// with the active one, and the answer says so. When a later document of a split scan fails,
/// the saved ones are done and the window keeps the rest with the error.
#[tauri::command]
async fn quick_save(
    app: AppHandle,
    st: State<'_, AppState>,
    name: String,
    targets: Option<Vec<SaveTarget>>,
) -> Result<QuickSaved, String> {
    // "Finish": a document collected with "Continue scanning" is complete
    end_quick_collect(&app);
    let (order, ids, profile, gone, choices, mut result) = {
        let mut q = lock(&st.quick);
        let Some(view) = q.as_mut() else {
            return Err(t("quick.nothing_to_save"));
        };
        if view.saving {
            return Err(t("quick.already_saving"));
        }
        view.saving = true;
        let (profile, gone) = st.core.bound_profile(&view.result.profile);
        let order = save_order(&view.result.pages, profile.drop_blank);
        // blank pages left out are discarded with the rest
        let ids: Vec<u64> = view.result.pages.iter().map(|p| p.id).collect();
        let result = view.result.clone();
        (order, ids, profile, gone, view.choices.clone(), result)
    };
    // in the order of the scans, and "Quit" waits for it
    let mut turn = app.state::<automation::AutoState>().hub.turn();
    turn.come().await;
    if gone {
        st.core
            .log()
            .warn("small window: the scan's profile was deleted, saving with the active one");
    }
    let saved = if profile.automatic {
        // each document with its own profile, or the one chosen for it
        st.core.save_auto(&order, profile.clone(), &choices).await
    } else if let Some(targets) = targets.filter(|_| profile.ask_targets) {
        // the targets ticked in the window
        st.core
            .save_parts_to(&order, Some(&name), &profile, &targets)
            .await
    } else {
        st.core.save_parts_as(&order, Some(&name), &profile).await
    };
    let mut q = lock(&st.quick);
    // closed meanwhile, another one may be there
    let mut own = q
        .as_mut()
        .filter(|v| v.result.pages.first().map(|p| p.id) == ids.first().copied());
    if let Some(view) = &mut own {
        view.saving = false;
    }
    let (saved, error) = match saved {
        Ok(saved) => {
            let error = saved.error.clone();
            (Some(saved), error)
        }
        Err(e) => (None, Some(e)),
    };
    let print = print_later(
        &app,
        saved
            .as_ref()
            .map(|s| after_saved(&app, s))
            .unwrap_or_default(),
    );
    if let Some(error) = error {
        let done = saved.map(|s| s.done).unwrap_or_default();
        st.core.discard(&done);
        result.pages.retain(|p| !done.contains(&p.id));
        result.error = Some(error.clone());
        match own {
            Some(view) => view.result = result,
            None => {
                drop(q);
                to_main(&app, result);
                show_main(&app);
            }
        }
        return Err(error);
    }
    let Some(saved) = saved else {
        return Err(t("quick.nothing_to_save"));
    };
    let mut saved = SavedView::from(&saved);
    saved.ask_print(&print);
    st.core.discard(&ids);
    if let Some(view) = own {
        view.saved = Some(saved.clone());
    }
    Ok(QuickSaved {
        saved,
        note: gone.then(|| tf("quick.saved_with", &[("profile", &profile.name)])),
    })
}

/// Hands the pages to the main window for checking.
#[tauri::command]
fn quick_review(app: AppHandle, st: State<'_, AppState>) {
    let mut quick = lock(&st.quick);
    if quick.as_ref().is_some_and(|q| q.saving) {
        // saving runs: the pages end up in the PDF, the window stays
        return;
    }
    if let Some(q) = quick.take()
        && q.saved.is_none()
    {
        to_main(&app, q.result);
    }
    drop(quick);
    end_quick_collect(&app);
    show_main(&app);
    close_quick(&app);
}

#[tauri::command]
fn quick_discard(app: AppHandle, st: State<'_, AppState>) {
    let mut quick = lock(&st.quick);
    if quick.as_ref().is_some_and(|q| q.saving) {
        return;
    }
    let taken = quick.take();
    drop(quick);
    if let Some(q) = taken {
        let ids: Vec<u64> = q.result.pages.iter().map(|p| p.id).collect();
        if q.saved.is_none() && !ids.is_empty() {
            st.core
                .log()
                .info(format!("{} pages discarded in the small window", ids.len()));
        }
        st.core.discard(&ids);
    }
    end_quick_collect(&app);
    close_quick(&app);
}

#[tauri::command]
fn quick_close(app: AppHandle, st: State<'_, AppState>) {
    // after saving: nothing pending any more
    let mut quick = lock(&st.quick);
    if quick.as_ref().is_some_and(|q| q.saved.is_some())
        && let Some(v) = quick.take().and_then(|q| q.saved)
    {
        // closed over the question whether to print: no
        lock(&st.to_print).answered(&v.print_files);
    }
    drop(quick);
    close_quick(&app);
}

/// "All recently saved" in the small window: it closes (its pages are saved) and the main
/// window shows the list.
#[tauri::command]
fn quick_recent(app: AppHandle, st: State<'_, AppState>) {
    quick_close(app.clone(), st);
    show_recent(&app);
}

/// Opens the main window on the list of recently saved documents.
fn show_recent(app: &AppHandle) {
    let now = lock(&app.state::<AppState>().main).request_recent();
    if now {
        let _ = app.emit_to("main", "show-recent", ());
    }
    show_main(app);
}

// ---- after saving ---------------------------------------------------------------------------

/// Whether a Lectoscan window is in view (shown and not minimised): then it tells what was
/// saved, else the notification does.
fn window_in_view(app: &AppHandle) -> bool {
    ["main", "quick"].iter().any(|label| {
        app.get_webview_window(label)
            .is_some_and(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false))
    })
}

/// The documents just saved from a window or with the Scan button: what their profiles do
/// after saving runs in the background (a mail program may hold the call until its window
/// closes). Printing is left to the window, which asks first: returns the documents whose
/// profile wants it. Documents of one profile go together (one e-mail, one program start).
fn after_saved(app: &AppHandle, saved: &SavedParts) -> Vec<PrintDoc> {
    let settings = app.state::<AppState>().core.settings();
    let mut print = Vec::new();
    let mut groups: Vec<(Profile, Vec<PathBuf>)> = Vec::new();
    for part in saved.parts.iter().filter(|p| !p.files.is_empty()) {
        let Some(p) = settings.profiles.iter().find(|p| p.id == part.profile) else {
            continue;
        };
        match p.after_save {
            AfterSave::Nothing => {}
            AfterSave::Print => print.push(PrintDoc {
                files: part.files.iter().map(|f| f.display().to_string()).collect(),
                pages: part.pages,
            }),
            _ => match groups.iter_mut().find(|(q, _)| q.id == p.id) {
                Some((_, files)) => files.extend(part.files.iter().cloned()),
                None => groups.push((p.clone(), part.files.clone())),
            },
        }
    }
    for (p, files) in groups {
        let app = app.clone();
        std::thread::spawn(move || {
            let log = app.state::<AppState>().core.log().clone();
            let action = p.after_save;
            log.info(format!("after saving: {action:?}, {} files", files.len()));
            let done = after_save::plan_with_recipients(
                action,
                &files,
                &p.open_with,
                &p.email_to,
                &Os::this(),
            )
            .and_then(|l| after_save::run_all(&after_save::System, &l));
            if let Err(text) = done {
                log.warn(format!("after saving: {action:?} failed"));
                after_failed(&app, text, &files);
            }
        });
    }
    print
}

/// Keeps `docs` for the small window's question; returns all it has to ask about.
fn print_later(app: &AppHandle, docs: Vec<PrintDoc>) -> Vec<PrintDoc> {
    lock(&app.state::<AppState>().to_print).add(docs).to_vec()
}

/// The small window's question whether to print `files` was answered: it is not asked again.
#[tauri::command]
fn print_answered(st: State<'_, AppState>, files: Vec<String>) {
    lock(&st.to_print).answered(&files);
    if let Some(v) = lock(&st.quick).as_mut().and_then(|q| q.saved.as_mut())
        && v.print_files.iter().all(|f| files.contains(f))
    {
        v.ask_print(&[]);
    }
}

/// What a failed action after saving shows: the windows show it (`after-failed`); with none
/// in view, the notification (a click opens the folder, to attach or print by hand).
fn after_failed(app: &AppHandle, text: String, files: &[PathBuf]) {
    let _ = app.emit("after-failed", &text);
    if !window_in_view(app) && app.state::<AppState>().core.settings().notify_saved {
        let folder = files.first().and_then(|f| f.parent()).map(PathBuf::from);
        notify::show(app.config().identifier.clone(), text, folder);
    }
}

/// Every document saved (from the windows, the Scan button, scripts and Home Assistant): the
/// notification, when it is wanted and no window is in view.
async fn follow_saved(app: AppHandle) {
    use tokio::sync::broadcast::error::RecvError;
    let mut events = app.state::<automation::AutoState>().hub.subscribe();
    loop {
        match events.recv().await {
            Ok(AutoEvent::Saved(doc)) => saved_notice(&app, doc.id),
            Ok(_) | Err(RecvError::Lagged(_)) => {}
            Err(RecvError::Closed) => return,
        }
    }
}

/// The notification for the recently saved document `id`: its file name and folder only.
fn saved_notice(app: &AppHandle, id: u64) {
    let core = app.state::<AppState>().core.clone();
    if !core.settings().notify_saved || window_in_view(app) {
        return;
    }
    let Some(entry) = core.recent_entry(id) else {
        return;
    };
    let text = after_save::notification_text(&entry.files, &entry.title);
    notify::show(
        app.config().identifier.clone(),
        text,
        after_save::click_target(&entry.files),
    );
}

/// Asks for the program to open documents with; `None` if cancelled. Only a program
/// [`after_save::check_program`] takes.
async fn choose_program(app: &AppHandle) -> Result<Option<PathBuf>, String> {
    let mut dialog = app.dialog().file().set_title(t("after.pick_title"));
    if cfg!(windows) {
        dialog = dialog.add_filter(t("after.pick_filter"), &["exe", "ps1"]);
    } else if cfg!(target_os = "macos") {
        dialog = dialog.add_filter(t("after.pick_filter"), &["app"]);
    }
    let Some(picked) = dialog.blocking_pick_file() else {
        return Ok(None);
    };
    let path = picked.into_path().map_err(|e| e.to_string())?;
    after_save::check_program(&path)?;
    Ok(Some(path))
}

/// The profile editor's "Choose program": the program's path, or `None` if cancelled.
#[tauri::command]
async fn pick_program(app: AppHandle) -> Result<Option<String>, String> {
    Ok(choose_program(&app).await?.map(|p| p.display().to_string()))
}

/// Keep a mixed stack together when nobody is addressed. Otherwise a draft must only
/// contain its own profile's files. A deleted profile leaves the To line empty.
fn mail_groups(
    profiles: &[Profile],
    files: Vec<PathBuf>,
    ids: &[String],
) -> Vec<(String, Vec<PathBuf>)> {
    let recipient = |id: &str| {
        profiles
            .iter()
            .find(|p| p.id == id)
            .map_or("", |p| p.email_to.as_str())
    };
    if !ids.iter().any(|id| !recipient(id).is_empty()) {
        return vec![(String::new(), files)];
    }
    let mut groups: Vec<(&str, Vec<PathBuf>)> = Vec::new();
    for (id, file) in ids.iter().zip(files) {
        if let Some((_, files)) = groups.iter_mut().find(|(key, _)| *key == id) {
            files.push(file);
        } else {
            groups.push((id, vec![file]));
        }
    }
    groups
        .into_iter()
        .map(|(id, files)| (recipient(id).to_owned(), files))
        .collect()
}

/// Does `action` with saved `files` of the profile `profile` (a button in the windows; for
/// printing the window has asked). "Open with" without a usable program asks for one first and
/// keeps it in the profile.
async fn run_after(
    app: AppHandle,
    action: AfterSave,
    files: Vec<PathBuf>,
    profile: String,
    file_profiles: Option<Vec<String>>,
) -> Result<(), String> {
    after_save::check_files(&files)?;
    let core = app.state::<AppState>().core.clone();
    let profiles = core.settings().profiles;
    let mut program = profiles
        .iter()
        .find(|p| p.id == profile)
        .map(|p| p.open_with.clone())
        .unwrap_or_default();
    if action == AfterSave::OpenWith && after_save::check_program(&program).is_err() {
        let Some(picked) = choose_program(&app).await? else {
            return Ok(());
        };
        program = picked;
        let found = core
            .settings()
            .profiles
            .iter()
            .find(|p| p.id == profile && !p.automatic)
            .cloned();
        if let Some(mut p) = found {
            p.open_with.clone_from(&program);
            if let Ok(s) = core.save_profile(p) {
                let _ = app.emit("settings-changed", &s);
            }
        }
    }
    core.log().info(format!(
        "after saving, by hand: {action:?}, {} files",
        files.len()
    ));
    tauri::async_runtime::spawn_blocking(move || {
        let os = Os::this();
        let mut launches = Vec::new();
        if action == AfterSave::Email {
            let ids = file_profiles.unwrap_or_else(|| vec![profile; files.len()]);
            if ids.len() != files.len() {
                return Err(t("after.no_file"));
            }
            for (to, files) in mail_groups(&profiles, files, &ids) {
                launches.extend(after_save::plan_with_recipients(
                    action, &files, &program, &to, &os,
                )?);
            }
        } else {
            launches = after_save::plan(action, &files, &program, &os)?;
        }
        after_save::run_all(&after_save::System, &launches)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A button after saving in the small or the main window, for the `files` just saved with the
/// profile `profile`.
#[tauri::command]
async fn after_run(
    app: AppHandle,
    action: AfterSave,
    files: Vec<String>,
    profile: String,
    file_profiles: Option<Vec<String>>,
) -> Result<(), String> {
    let files = files.into_iter().map(PathBuf::from).collect();
    run_after(app, action, files, profile, file_profiles).await
}

/// A button after saving for the recently saved document `id`: its files, its profile.
#[tauri::command]
async fn recent_after(app: AppHandle, id: u64, action: AfterSave) -> Result<(), String> {
    let entry = app
        .state::<AppState>()
        .core
        .recent_entry(id)
        .ok_or_else(|| t("recent.gone"))?;
    if entry.files.is_empty() {
        return Err(t("recent.no_file"));
    }
    run_after(app, action, entry.files, entry.profile, None).await
}

// ---- recently saved documents -------------------------------------------------------------

/// The recently saved documents, newest first, with whether their files are still there.
/// Off the main thread: looking at a drive that is not connected may take a while.
#[tauri::command]
async fn recent_list(st: State<'_, AppState>) -> Result<Vec<history::View>, String> {
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.recent())
        .await
        .map_err(|e| e.to_string())
}

/// The first file of the recently saved document `id`, if it is still there and a scan
/// Lectoscan saves (see [`openable`]).
fn recent_file(st: &AppState, id: u64) -> Result<String, String> {
    let entry = st.core.recent_entry(id).ok_or_else(|| t("recent.gone"))?;
    let first = entry
        .files
        .first()
        .ok_or_else(|| t("recent.no_file"))?
        .display()
        .to_string();
    if !openable(&first, false) {
        let name = std::path::Path::new(&first)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        return Err(tf("recent.missing", &[("name", &name)]));
    }
    Ok(first)
}

/// Opens the recently saved document `id` (its first file) with the system's program.
#[tauri::command]
fn recent_open(st: State<'_, AppState>, id: u64) -> Result<(), String> {
    open_path(&recent_file(&st, id)?);
    Ok(())
}

/// Shows the recently saved document `id` in its folder, selected in Explorer (Linux: opens
/// the folder).
#[tauri::command]
fn recent_show(st: State<'_, AppState>, id: u64) -> Result<(), String> {
    show_in_folder(std::path::Path::new(&recent_file(&st, id)?));
    Ok(())
}

/// Renames the files of the recently saved document `id`; returns it as the list shows it.
#[tauri::command]
async fn recent_rename(
    st: State<'_, AppState>,
    id: u64,
    name: String,
) -> Result<history::View, String> {
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.recent_rename(id, &name))
        .await
        .map_err(|e| e.to_string())?
}

/// Moves the files of the recently saved document `id` into the folder of the profile
/// `profile`; returns it as the list shows it.
#[tauri::command]
async fn recent_move(
    st: State<'_, AppState>,
    id: u64,
    profile: String,
) -> Result<history::View, String> {
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.recent_move(id, &profile))
        .await
        .map_err(|e| e.to_string())?
}

/// Takes the recently saved document `id` off the list (its files stay).
#[tauri::command]
fn recent_remove(st: State<'_, AppState>, id: u64) -> Result<(), String> {
    st.core.recent_remove(id)
}

/// Moves the files of the recently saved document `id` to the recycle bin and takes it off the list.
#[tauri::command]
async fn recent_delete(st: State<'_, AppState>, id: u64) -> Result<(), String> {
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.recent_delete(id, trash::put))
        .await
        .map_err(|e| e.to_string())?
}

/// The list of recently saved documents changed: the tray menu follows, the windows reload it.
fn recent_changed(app: &AppHandle) {
    // scripts and Home Assistant hear of every document saved
    if let Some(st) = app.try_state::<automation::AutoState>() {
        st.hub.history_changed();
    }
    refresh_tray_recent(app);
    let _ = app.emit("history-changed", ());
}

/// How many recently saved documents the tray menu offers.
const TRAY_RECENT: usize = 5;

/// A file name as a menu item's text: `&` would underline the next letter, very long names
/// are cut.
fn menu_text(name: &str) -> String {
    const MAX: usize = 60;
    let mut text: String = name.chars().take(MAX).collect();
    if name.chars().count() > MAX {
        text.push('…');
    }
    text.replace('&', "&&")
}

/// Fills the tray menu's "Recently saved" with the last [`TRAY_RECENT`] documents that have a
/// file on this PC, and "All recently saved" for the window.
fn refresh_tray_recent(app: &AppHandle) {
    let Some(menu) = app.try_state::<TrayMenu>() else {
        return;
    };
    let sub = &menu.recent;
    let _ = sub.set_text(t("recent.title"));
    while let Ok(Some(_)) = sub.remove_at(0) {}
    let entries = app.state::<AppState>().core.recent_entries();
    let with_files: Vec<_> = entries
        .iter()
        .filter(|e| !e.files.is_empty())
        .take(TRAY_RECENT)
        .collect();
    for e in &with_files {
        let name = e.files[0]
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Ok(item) = MenuItem::with_id(
            app,
            format!("{RECENT_ITEM}{}", e.id),
            menu_text(&name),
            true,
            None::<&str>,
        ) {
            let _ = sub.append(&item);
        }
    }
    if with_files.is_empty()
        && let Ok(item) = MenuItem::new(app, t("recent.empty"), false, None::<&str>)
    {
        let _ = sub.append(&item);
    }
    if let Ok(sep) = PredefinedMenuItem::separator(app) {
        let _ = sub.append(&sep);
    }
    if let Ok(item) = MenuItem::with_id(app, "recent-all", t("recent.all"), true, None::<&str>) {
        let _ = sub.append(&item);
    }
}

/// Menu ids of the tray's recently saved documents: this prefix and the entry's id.
const RECENT_ITEM: &str = "recent:";

/// A recently saved document was picked in the tray menu: opened when its file is there, else
/// the window shows the list (where it is marked as missing).
fn open_recent_from_tray(app: &AppHandle, id: &str) {
    let st = app.state::<AppState>();
    let file = id.parse::<u64>().ok().map(|id| recent_file(&st, id));
    match file {
        Some(Ok(path)) => open_path(&path),
        _ => show_recent(app),
    }
}

/// A newer version was found in the background: the window shows it, the tray says so.
fn announce_update(app: &AppHandle, info: &UpdateInfo) {
    let _ = app.emit("update-available", info);
    if let (Some(tray), Some(v)) = (app.tray_by_id("main"), &info.version) {
        // a running scan keeps its progress there; the update shows once it is done
        if lock(&app.state::<AppState>().view).progress.is_none() {
            let _ = tray.set_tooltip(Some(tf("tray.update_available", &[("version", v)])));
        }
    }
}

/// Why an update must wait now, if it must: never in the middle of a scan or with pages unsaved.
fn update_blocked(app: &AppHandle) -> Result<(), String> {
    let st = app.state::<AppState>();
    let v = lock(&st.view);
    if v.scanning || v.waiting.is_some() || v.saving {
        return Err(t("update.wait_scan"));
    }
    drop(v);
    if airscan::job_open(app) {
        return Err(t("update.wait_airscan"));
    }
    if lock(&st.quick).as_ref().is_some_and(|q| q.saved.is_none()) {
        return Err(t("update.wait_quick"));
    }
    if lock(&st.main).has_pages() {
        return Err(t("update.wait_pages"));
    }
    Ok(())
}

/// What is known about updates, without asking the server.
#[tauri::command]
fn update_known(app: AppHandle) -> UpdateInfo {
    updater::known(&app)
}

/// Writes the result of looking for an update into the log.
fn log_update_check(log: &Log, r: &Result<UpdateInfo, String>) {
    match r {
        Ok(UpdateInfo {
            version: Some(v), ..
        }) => log.info(format!("update check: version {v} is available")),
        Ok(_) => log.info("update check: up to date"),
        Err(e) => log.warn(format!("update check failed: {e}")),
    }
}

/// Asks the server now.
#[tauri::command]
async fn update_check(app: AppHandle) -> Result<UpdateInfo, String> {
    let r = updater::check(&app).await;
    log_update_check(app.state::<AppState>().core.log(), &r);
    let info = r?;
    if info.version.is_some() {
        announce_update(&app, &info);
    }
    Ok(info)
}

/// Installs the update found (backup first, never in the middle of work); the app restarts.
#[tauri::command]
async fn update_install(app: AppHandle) -> Result<(), String> {
    update_blocked(&app)?;
    let core = app.state::<AppState>().core.clone();
    let again = app.clone();
    core.log().info("update: downloading");
    let done = updater::install(
        &app,
        |version| {
            core.log().info(format!(
                "update: replacing version {version}, files backed up"
            ));
            core.backup_before_update(version)?;
            core.mark_update(version)
        },
        || {
            core.take_update_marker();
        },
        move || update_blocked(&again),
    )
    .await;
    if let Err(e) = &done {
        core.log().error(format!("update failed: {e}"));
    }
    done
}

/// The window has shown that Lectoscan was updated.
#[tauri::command]
fn update_seen(app: AppHandle) {
    updater::forget_updated(&app);
}

/// The document a newly opened main window shows again (pages, order, name, folder).
#[tauri::command]
fn main_restore(st: State<'_, AppState>) -> Option<serde_json::Value> {
    lock(&st.main).restore()
}

/// The main window listens now: scans and a scan request that waited for it.
#[tauri::command]
fn main_ready(st: State<'_, AppState>) -> Pending {
    lock(&st.main).ready()
}

/// The main window keeps its document here on every change, for when it is opened again.
#[tauri::command]
fn main_stash(st: State<'_, AppState>, doc: serde_json::Value) {
    lock(&st.main).stash(doc);
}

/// Opens a file or folder with the system's default program (see
/// [`after_save::System`]).
fn open_path(path: &str) {
    let _ = after_save::System.run(&Launch::Open(PathBuf::from(path)));
}

/// Whether the window may open `path`: an existing folder (`folder`), or an existing PDF or
/// JPEG file. The system's file manager would also start programs, follow links and take
/// switches, so nothing else is handed to it.
fn openable(path: &str, folder: bool) -> bool {
    let path = std::path::Path::new(path);
    if !path.is_absolute() {
        return false;
    }
    if folder {
        return path.is_dir();
    }
    let scan = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        ["pdf", "jpg", "jpeg"]
            .iter()
            .any(|x| e.eq_ignore_ascii_case(x))
    });
    scan && path.is_file()
}

#[tauri::command]
fn open_folder(path: String) {
    if openable(&path, true) {
        open_path(&path);
    }
}

#[tauri::command]
fn open_file(path: String) {
    if openable(&path, false) {
        open_path(&path);
    }
}

/// Opens the Windows settings page where languages are added; nothing on other systems.
#[tauri::command]
fn open_language_settings() {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer.exe")
        .arg("ms-settings:regionlanguage")
        .spawn()
        .map(after_save::reap);
}

/// Shows `file` selected in Explorer; elsewhere opens its folder. Only for files
/// [`openable`] takes.
fn show_in_folder(file: &std::path::Path) {
    let _ = after_save::System.run(&Launch::Reveal(file.to_path_buf()));
}

/// Steers the built-in test scanner (only in builds with the `fake` feature).
#[tauri::command]
fn dev_fake(app: AppHandle, action: String, n: u32, text: String) -> Result<(), String> {
    #[cfg(feature = "fake")]
    if let Some(d) = app.try_state::<dev::Dev>() {
        return dev::command(&d, &action, n, &text);
    }
    let _ = (app, action, n, text);
    Err("test scanner not active".into())
}

/// A page's answer to an `eval` from the control folder (only in builds with the `fake`
/// feature and `LECTOSCAN_FAKE_CONTROL`).
#[tauri::command]
fn dev_eval_done(id: String, value: String) -> Result<(), String> {
    #[cfg(feature = "fake")]
    if dev::control_dir().is_some() {
        return dev::answer(&id, &value);
    }
    let _ = (id, value);
    Err("test scanner not active".into())
}

/// The tray menu's texts as the system shows them (only in builds with the `fake` feature), so
/// the test driver can check that they follow a language switch.
#[tauri::command]
fn dev_tray_texts(app: AppHandle) -> Result<Vec<String>, String> {
    #[cfg(feature = "fake")]
    if let Some(m) = app.try_state::<TrayMenu>() {
        return dev::tray_texts(&m.menu);
    }
    let _ = app;
    Err("test scanner not active".into())
}

/// Longest time quitting waits for scans that are still being saved. Their pages are on the disk
/// and are offered at the next start, should it take longer.
const QUIT_LIMIT: Duration = Duration::from_secs(180);

/// Ends Lectoscan once the scans saved behind are saved; asked for again meanwhile, at once.
/// `discard`: the user wants to lose the pages the windows still show.
async fn quit(app: AppHandle, discard: bool) {
    let core = app.state::<AppState>().core.clone();
    if app
        .state::<AppState>()
        .quitting
        .swap(true, Ordering::SeqCst)
    {
        core.log().info("quit: asked for again, ending at once");
        app.exit(0);
        return;
    }
    // only the pages the user was asked about: others may still come and be saved
    let asked = if discard {
        unsaved_ids(&app)
    } else {
        Vec::new()
    };
    let hub = app.state::<automation::AutoState>().hub.clone();
    if hub.saving() > 0 {
        core.log()
            .info(format!("quit: {} scans are saved first", hub.saving()));
    }
    let saved = tokio::time::timeout(QUIT_LIMIT, hub.all_saved())
        .await
        .is_ok();
    if !saved {
        core.log()
            .warn("quit: a scan is not saved yet, its pages are offered at the next start");
    } else {
        core.discard(&asked);
    }
    airscan::stop(&app).await;
    automation::stop(&app).await;
    core.shutdown().await;
    // pages not saved are offered at the next start, those taken out are not
    core.discard(&lock(&app.state::<AppState>().main).removed());
    app.exit(0);
}

/// Scanned pages not saved yet: in the main window and in the small window.
fn unsaved_pages(app: &AppHandle) -> usize {
    unsaved_ids(app).len()
}

fn unsaved_ids(app: &AppHandle) -> Vec<u64> {
    let st = app.state::<AppState>();
    let mut ids: Vec<u64> = lock(&st.quick)
        .iter()
        .filter(|q| q.saved.is_none())
        .flat_map(|q| q.result.pages.iter().map(|p| p.id))
        .collect();
    ids.extend(lock(&st.main).page_ids());
    ids
}

/// Asks whether to quit although `n` scanned pages are not saved: "Quit" quits and discards
/// them, "Back" keeps the window open. A second close request while the question is open does
/// nothing.
fn ask_quit(window: &tauri::Window, n: usize, scanning: bool) {
    let st = window.state::<AppState>();
    if st.asking_quit.swap(true, Ordering::SeqCst) {
        return;
    }
    let text = if scanning {
        t("quit.scanning")
    } else if n == 1 {
        t("quit.unsaved_one")
    } else {
        tf("quit.unsaved_many", &[("n", &n.to_string())])
    };
    let app = window.app_handle().clone();
    window
        .dialog()
        .message(text)
        .title("Lectoscan")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            t("quit.quit"),
            t("quit.back"),
        ))
        .parent(window)
        .show(move |quit_anyway| {
            let st = app.state::<AppState>();
            st.asking_quit.store(false, Ordering::SeqCst);
            if quit_anyway {
                // pages that came while the question was open are offered at the next start
                let discard = !scanning && unsaved_pages(&app) <= n;
                if discard {
                    st.core
                        .log()
                        .info(format!("quit: {n} unsaved pages discarded"));
                }
                tauri::async_runtime::spawn(quit(app.clone(), discard));
            }
        });
}

/// Whether the tray icon can be seen, so that a hidden main window can be found again.
/// Always on Windows and macOS (the menu bar); on Linux only while a tray host runs (see
/// [`tray_host`]).
fn tray_visible(app: &AppHandle) -> bool {
    #[cfg(target_os = "linux")]
    {
        app.try_state::<tray_host::TrayHost>()
            .is_some_and(|h| h.present())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = app;
        true
    }
}

/// Sets up the tray icon. On Linux only with a session bus: without one, libayatana-appindicator
/// would block the start for good, and no tray host could show the icon anyway.
fn tray(app: &tauri::App) -> tauri::Result<()> {
    #[cfg(target_os = "linux")]
    {
        let host = tray_host::TrayHost::connect();
        let has_bus = host.has_bus();
        app.manage(host);
        if !has_bus {
            eprintln!("Lectoscan: no session D-Bus, so no tray icon");
            return Ok(());
        }
    }

    let open = MenuItem::with_id(app, "open", t("tray.open"), true, None::<&str>)?;
    let scan = MenuItem::with_id(app, "scan", t("tray.scan"), true, None::<&str>)?;
    let recent = Submenu::with_id(app, "recent", t("recent.title"), true)?;
    let quit_item = MenuItem::with_id(app, "quit", t("tray.quit"), true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &scan, &recent, &quit_item])?;
    let mut b = TrayIconBuilder::with_id("main")
        .tooltip("Lectoscan")
        .menu(&menu)
        // macOS: a menu bar item opens its menu on a click; elsewhere a click opens the window
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, ev| match ev.id.as_ref() {
            "open" => show_main(app),
            "scan" => {
                let now = lock(&app.state::<AppState>().main).request_scan();
                if now {
                    let _ = app.emit_to("main", "start-scan", ());
                }
                show_main(app);
            }
            "quit" => {
                let app = app.clone();
                tauri::async_runtime::spawn(quit(app, false));
            }
            "recent-all" => show_recent(app),
            id => {
                if let Some(entry) = id.strip_prefix(RECENT_ITEM) {
                    open_recent_from_tray(app, entry);
                }
            }
        })
        .on_tray_icon_event(|tray, ev| {
            if cfg!(target_os = "macos") {
                return;
            }
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                show_main(tray.app_handle());
            }
        });
    // the symbol without its tile: light ink on a dark taskbar, dark ink on a light one; on
    // macOS the dark ink as a template image, which the menu bar draws in its own colour
    let ink: &[u8] = if diag::light_taskbar() || cfg!(target_os = "macos") {
        include_bytes!("../icons/tray-dark-ink.png")
    } else {
        include_bytes!("../icons/tray-light-ink.png")
    };
    match tauri::image::Image::from_bytes(ink) {
        Ok(icon) if cfg!(target_os = "macos") => b = b.icon_templated(icon),
        Ok(icon) if cfg!(windows) => b = b.icon(icon),
        // Linux does not say whether the panel is light or dark: the symbol on its tile shows on both
        _ => {
            if let Some(icon) = app.default_window_icon() {
                b = b.icon(icon.clone());
            }
        }
    }
    // from a Flatpak: the panel outside reads the icon's file, and of the sandbox's folders the
    // cache has the same path there. A crash leaves files behind, so the folder starts empty.
    #[cfg(target_os = "linux")]
    if let (Some(_), Some(cache)) = (flatpak_id(), std::env::var_os("XDG_CACHE_HOME")) {
        let icons = std::path::Path::new(&cache).join("tray");
        let _ = std::fs::remove_dir_all(&icons);
        if std::fs::create_dir_all(&icons).is_ok() {
            b = b.temp_dir_path(icons);
        }
    }
    b.build(app)?;
    app.manage(TrayMenu {
        #[cfg(feature = "fake")]
        menu: menu.clone(),
        open,
        scan,
        recent,
        quit: quit_item,
    });
    refresh_tray_recent(app.handle());
    Ok(())
}

/// Serves `http://page.localhost/<id>`: the JPEG of a scanned page; `…/raw/<id>`: the page as
/// scanned, for the frame editor.
fn page_response(app: &AppHandle, path: &str) -> tauri::http::Response<Cow<'static, [u8]>> {
    let path = path.trim_start_matches('/');
    let core = &app.state::<AppState>().core;
    let jpeg = match path.strip_prefix("raw/") {
        Some(raw) => raw
            .parse::<u64>()
            .ok()
            .and_then(|id| core.page_raw_jpeg(id)),
        None => path.parse::<u64>().ok().and_then(|id| core.page_jpeg(id)),
    };
    let b = tauri::http::Response::builder().header("Access-Control-Allow-Origin", "*");
    match jpeg {
        Some(data) => b
            .header("Content-Type", "image/jpeg")
            .header("Cache-Control", "max-age=31536000, immutable")
            .body(Cow::Owned(data)),
        None => b.status(404).body(Cow::Borrowed(&[][..])),
    }
    .unwrap_or_else(|_| tauri::http::Response::new(Cow::Borrowed(&[][..])))
}

/// Logs what was taken over from the app's old name Onyxscan at this start (`moved`: the app
/// folder, `old_env`: the environment variables) and, after the folder was copied, copies the
/// secrets of the old name (never in builds with the test scanner, which keep them in memory).
fn log_old_name(core: &Arc<Core>, moved: &FolderMove, old_env: &[String]) {
    for name in old_env {
        core.log().info(format!(
            "{name} read from its old name {}",
            name.replacen(legacy::ENV_PREFIX, legacy::OLD_ENV_PREFIX, 1)
        ));
    }
    match moved {
        FolderMove::Copied { from } => {
            core.log().info(format!(
                "app folder of the old name copied from {} (it stays as it was)",
                from.display()
            ));
            if !cfg!(feature = "fake") {
                let core = core.clone();
                // the credential store may take a moment or ask to be unlocked
                tauri::async_runtime::spawn_blocking(move || {
                    core.copy_old_secrets(&lectoscan_app::secrets::SystemStore::old_name());
                });
            }
        }
        FolderMove::Failed(e) => core
            .log()
            .warn(format!("app folder of the old name not taken over: {e}")),
        FolderMove::Nothing => {}
    }
}

fn main() {
    if lectoscan_app::sane::start() {
        // this run was the helper for SANE
        return;
    }
    // SAFETY: first thing in main, before any other thread (WebView2, Tauri's runtime) starts.
    let old_env = unsafe { legacy::adopt_old_env() };
    // Without WebView2 Tauri would end silently with exit code 101.
    #[cfg(windows)]
    if !webview_check::ensure() {
        std::process::exit(1);
    }
    let from_autostart = std::env::args().any(|a| a == AUTOSTART_ARG);
    let dirs = AppDirs::standard();
    let moved = legacy::adopt_old_folder(&legacy::old_dirs().base, &dirs.base);
    let logs = dirs.logs();
    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default();
    #[cfg(feature = "fake")]
    let core = {
        let core = match dev::start() {
            Some((ep, d)) => {
                builder = builder.manage(d);
                Core::with_endpoint(dirs, ep)
            }
            None => Core::new(dirs),
        };
        let core = match dev::secret_store() {
            Some(store) => core.with_secret_store(store),
            None => core,
        };
        let core = core
            .with_raw_scans()
            .with_rescue()
            .with_outbox(false)
            .with_rest()
            .with_text_models();
        match dev::scansnap_profiles_file() {
            Some(file) => Arc::new(core.with_scansnap_file(file)),
            None => Arc::new(core),
        }
    };
    #[cfg(not(feature = "fake"))]
    let core = Arc::new(
        Core::new(dirs)
            .with_raw_scans()
            .with_rescue()
            .with_outbox(false)
            .with_rest()
            .with_text_models(),
    );
    diag::install_panic_hook(core.log().clone());
    texts::set_language(core.settings().language.resolve());
    start::watch(logs);
    builder
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(hotkey::plugin(on_hotkey))
        .manage(hotkey::HotkeyState::default())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(UpdateState::after_update(core.take_update_marker()))
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .arg(AUTOSTART_ARG)
                .build(),
        )
        .manage(AppState {
            core: core.clone(),
            view: Mutex::new(StateView {
                state: "searching",
                text: t("status.searching"),
                ..StateView::default()
            }),
            quick: Mutex::new(None),
            main: Mutex::new(MainState::default()),
            asking_quit: AtomicBool::new(false),
            collect: Mutex::new(None),
            countdown: Countdown::default(),
            quick_closing: AtomicBool::new(false),
            quick_windows: AtomicU64::new(0),
            quick_content: AtomicU64::new(0),
            scans: AtomicU64::new(0),
            behind: AtomicU64::new(0),
            to_print: Mutex::default(),
            quitting: AtomicBool::new(false),
        })
        .register_uri_scheme_protocol("page", |ctx, req| {
            page_response(ctx.app_handle(), req.uri().path())
        })
        .setup(move |app| {
            // here, not earlier: a second start ends in the single-instance plugin before setup
            // and only hands over to the running app, so it must not log a start
            core.log().info(format!(
                "Lectoscan {} started{}{} on {}",
                env!("CARGO_PKG_VERSION"),
                if from_autostart { " by autostart" } else { "" },
                if cfg!(feature = "fake") {
                    " (build with the test scanner)"
                } else {
                    ""
                },
                diag::os_description()
            ));
            start::begin(core.log());
            log_old_name(&core, &moved, &old_env);
            // the first scan should not wait for the text recognition to load
            lectoscan_app::core::warm_up_text_recognition(core.log().clone());
            #[cfg(target_os = "macos")]
            {
                // only the menu bar icon until the main window opens
                macos::dock(app.handle(), false);
                macos::set_menu(app.handle());
                app.handle().on_menu_event(|app, ev| {
                    if ev.id().as_ref() == macos::QUIT_ID {
                        tauri::async_runtime::spawn(quit(app.clone(), false));
                    }
                });
            }
            tray(app)?;
            // registered from the event loop, which the shortcut plugin dispatches to
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                apply_hotkey(&handle);
            });
            app.manage(automation::AutoState::new(core.clone(), app.handle()));
            let handle = app.handle().clone();
            core.on_history_change(move || recent_changed(&handle));
            tauri::async_runtime::spawn(automation::follow_scans(app.handle().clone()));
            tauri::async_runtime::spawn(lectoscan_automation::push::follow(
                app.state::<automation::AutoState>().hub.clone(),
            ));
            tauri::async_runtime::spawn(follow_saved(app.handle().clone()));
            let a = core.settings().automation;
            if a.api || a.mqtt {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    // a token made now is not shown: the settings card offers a new one
                    let _ = automation::apply(&handle).await;
                });
            }
            app.manage(airscan::AirScanState::default());
            if core.settings().airscan.on {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move { airscan::apply(&handle).await });
            }
            move_old_autostart(app.handle(), core.log(), core.settings().autostart);
            // macOS: the LaunchAgent is the truth (the user may remove it in System Settings, an
            // update keeps it); the setting and its checkbox follow it
            #[cfg(target_os = "macos")]
            if TOUCHES_AUTOSTART && let Ok(agent) = mac_agent(app.handle()) {
                use lectoscan_app::legacy::AutostartEntry as _;
                let on = agent.present().unwrap_or(false);
                if let Ok(true) = core.sync_autostart(on) {
                    core.log().info(format!(
                        "autostart: the setting follows the login item ({})",
                        if on { "on" } else { "off" }
                    ));
                }
            }
            // Windows and Linux: the installer removes the autostart entry when it replaces an
            // older version (also on updates); the setting says what the user wants, so put the
            // entry back.
            #[cfg(not(target_os = "macos"))]
            if core.settings().autostart {
                let _ = set_autostart(app.handle(), true);
            }
            // after an update the window opens and says so, even when started hidden
            let updated = updater::known(app.handle()).updated_from.is_some();
            if !from_autostart || !core.is_set_up() || updated {
                show_main(app.handle());
            } else {
                start::done();
            }
            tauri::async_runtime::spawn(watch(app.handle().clone()));
            tauri::async_runtime::spawn(raw_scans::tidy(core.clone()));
            let sender = core.clone();
            tauri::async_runtime::spawn(async move { sender.send_unsent().await });
            tauri::async_runtime::spawn(collect_timer(app.handle().clone()));
            #[cfg(feature = "fake")]
            dev::spawn_control(app.handle().clone());
            updater::check_in_background(
                app.handle().clone(),
                |app| app.state::<AppState>().core.settings().update_check,
                |app, r| log_update_check(app.state::<AppState>().core.log(), r),
                announce_update,
            );
            Ok(())
        })
        .on_page_load(|webview, payload| {
            // a reloaded main window (new language) listens only after `main_ready` again:
            // scans finishing meanwhile wait for it
            if webview.label() == "main" && payload.event() == PageLoadEvent::Finished {
                start::done();
            }
            if webview.label() == "main" && payload.event() == PageLoadEvent::Started {
                lock(&webview.app_handle().state::<AppState>().main).closed();
            }
        })
        .on_window_event(|window, event| {
            if let WindowEvent::ThemeChanged(now) = event {
                appearance::theme_changed(window.app_handle(), window.label(), *now);
            }
            if let WindowEvent::Focused(true) = event {
                window.state::<AppState>().core.wake();
            }
            if window.label() != "main" {
                return;
            }
            match event {
                // Closing ends the window and its webview; Lectoscan stays in the notification
                // area for the Scan button. Without a visible tray icon nothing could open the
                // window again: quit instead (Linux without a tray host), but ask first when
                // that would discard scanned pages.
                WindowEvent::CloseRequested { api, .. } => {
                    let app = window.app_handle();
                    let scanning = lock(&app.state::<AppState>().view).scanning;
                    match close_action(tray_visible(app), unsaved_pages(app), scanning) {
                        // from the close request on, scans wait for the next window: the
                        // closing one would not show them any more
                        CloseAction::Hide => lock(&app.state::<AppState>().main).closed(),
                        CloseAction::Quit => {
                            tauri::async_runtime::spawn(quit(app.clone(), false));
                        }
                        CloseAction::Ask(n) => {
                            api.prevent_close();
                            ask_quit(window, n, false);
                        }
                        CloseAction::AskScanning => {
                            api.prevent_close();
                            ask_quit(window, 0, true);
                        }
                    }
                }
                WindowEvent::Destroyed => {
                    lock(&window.app_handle().state::<AppState>().main).closed();
                    #[cfg(target_os = "macos")]
                    macos::dock(window.app_handle(), false);
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            appearances,
            accents,
            old_install,
            old_uninstall,
            panel_rename,
            pair_needs_panel,
            scanner_folders,
            scanner_folder_save,
            scanner_folder_delete,
            scanner_password_wanted,
            setup_kind,
            scanner_password_set,
            forget_certificate,
            hotkey_status,
            hotkey_pause,
            status,
            is_set_up,
            scan,
            scan_wait,
            scan_cancel,
            save_pdf,
            target_choices,
            part_sizes,
            auto_docs,
            separator_sheet,
            discard,
            suggested_name,
            settings_get,
            settings_set,
            profile_select,
            profile_save,
            profile_has_password,
            profile_has_token,
            profile_has_webdav_password,
            webdav_check,
            profile_has_s3_secret,
            s3_check,
            paperless_check,
            profile_delete,
            profile_move,
            import_read,
            import_apply,
            i18n,
            scanner_ip,
            set_scanner_ip,
            scanner_choice,
            choose_scanner,
            pair_backs,
            sane_view,
            sane_search,
            sane_at,
            sane_choose,
            sane_paper,
            test_connection,
            end_scansnap_home,
            search,
            pair,
            backup_save,
            backup_pick,
            backup_import,
            diag_save,
            pick_folder,
            quick_get,
            quick_choose,
            quick_save,
            quick_review,
            quick_discard,
            quick_close,
            quick_ready,
            quick_fit,
            quick_recent,
            quick_more,
            quick_finish,
            collect_end,
            recent_list,
            recent_open,
            recent_show,
            recent_rename,
            recent_move,
            recent_remove,
            recent_delete,
            recent_after,
            raw_scans::recent_again,
            raw_scans::raw_scans_info,
            raw_scans::raw_scans_delete,
            rescue::rescue_info,
            rescue::rescue_open,
            rescue::rescue_drop,
            rescue::keep_edits,
            unsent::unsent_list,
            unsent::unsent_now,
            unsent::unsent_drop,
            unsent::unsent_open,
            text_models::text_models_info,
            text_models::text_models_fetch,
            text_models::text_models_remove,
            after_run,
            print_answered,
            pick_program,
            open_folder,
            open_file,
            open_language_settings,
            dev_fake,
            dev_eval_done,
            dev_tray_texts,
            ocr_languages,
            main_restore,
            main_ready,
            main_stash,
            update_known,
            update_check,
            update_install,
            update_seen,
            page_edit::page_frame,
            page_edit::page_recrop,
            page_edit::page_join,
            page_edit::page_move,
            page_edit::pick_page_files,
            page_edit::pages_add,
            pdf_text::pdf_text_pick,
            pdf_text::pdf_text_read,
            pdf_text::pdf_text_stop,
            pdf_text::pdf_text_show,
            review::review_get,
            review::review_set,
            review::review_preview,
            review::review_reset,
            review::review_read_again,
            review::page_marks,
            automation::automation_get,
            automation::automation_set,
            automation::push_get,
            automation::push_set,
            automation::push_test,
            automation::automation_new_token,
            airscan::airscan_get,
            airscan::airscan_set
        ])
        .build(tauri::generate_context!())
        .map(|app| {
            app.run(|_app, event| {
                // the last window closing is no reason to end: the Scan button still counts.
                // Only "Quit" in the tray menu ends Lectoscan (with an exit code).
                match event {
                    tauri::RunEvent::ExitRequested {
                        code: None, api, ..
                    } => api.prevent_exit(),
                    // macOS: a click on the app in the Dock or Finder while it runs
                    #[cfg(target_os = "macos")]
                    tauri::RunEvent::Reopen { .. } => show_main(_app),
                    _ => {}
                }
            })
        })
        .unwrap_or_else(|e| start::failed(&e.to_string()));
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_small_window_grows_but_stays_on_the_screen() {
        use super::quick_place;
        // work area 0..1040 (a 1080 screen without its taskbar), frame 32, scale 1
        assert_eq!(quick_place(540.0, 1.0, 32, 200, 0, 1040), (540.0, None));
        // grows and its bottom would leave the screen: moved up
        assert_eq!(
            quick_place(800.0, 1.0, 32, 400, 0, 1040),
            (800.0, Some(208))
        );
        // taller than the screen: as tall as fits, at its top
        assert_eq!(
            quick_place(2000.0, 1.0, 32, 300, 0, 1040),
            (1008.0, Some(0))
        );
        // at 150 %: logical inside, physical edges
        assert_eq!(quick_place(800.0, 1.5, 45, 0, 0, 1560), (800.0, None));
        assert_eq!(quick_place(1200.0, 1.5, 45, 0, 0, 1560), (1010.0, None));
        // a screen above the main one (negative coordinates)
        assert_eq!(
            quick_place(700.0, 1.0, 32, -500, -1080, 1040),
            (700.0, Some(-772))
        );
    }

    #[test]
    fn connection_updates_keep_current_activity_and_drop_obsolete_quit_errors() {
        use super::{StateView, Waiting};
        let mut current = StateView {
            saving: true,
            waiting: Some(Waiting {
                left: 3,
                quick: false,
            }),
            collect: Some("main"),
            ending: true,
            ..StateView::default()
        };
        let mut observed = StateView::default();
        observed.keep_activity(&current);
        assert!(observed.saving && observed.ending);
        assert_eq!(observed.waiting, current.waiting);
        assert_eq!(observed.collect, current.collect);

        current.ending = false;
        current.saving = false;
        current.quit_error = Some("failed".into());
        current.rival_program = Some("ScanSnap Manager");
        observed.keep_activity(&current);
        assert!(!observed.ending && !observed.saving);
        assert!(observed.quit_error.is_none());
        observed.rival_program = current.rival_program;
        observed.keep_activity(&current);
        assert_eq!(observed.quit_error, current.quit_error);
    }

    #[test]
    fn split_mail_keeps_other_profiles_files_out_of_addressed_drafts() {
        use super::{Profile, mail_groups};
        let mut p = Profile {
            id: "letters".into(),
            ..Profile::default()
        };
        let groups = |p| {
            mail_groups(
                &[p],
                vec!["a".into(), "b".into(), "c".into()],
                &["letters".into(), "bills".into(), "letters".into()],
            )
        };
        assert_eq!(groups(p.clone()).len(), 1);
        p.email_to = "to@example.org".into();
        let grouped = groups(p);
        assert_eq!(grouped.len(), 2);
        assert_eq!(grouped[0].0, "to@example.org");
        assert_eq!(grouped[0].1, ["a", "c"].map(std::path::PathBuf::from));
        assert!(grouped[1].0.is_empty());
        assert_eq!(grouped[1].1, ["b"].map(std::path::PathBuf::from));
    }

    #[test]
    fn a_new_scan_never_takes_the_place_of_one_that_is_being_saved() {
        use super::{Format, QuickView, ScanResult, put_quick};
        let scan = |id| ScanResult {
            pages: vec![lectoscan_app::core::PageInfo {
                keep: None,
                id,
                sheet: 1,
                side: "front",
                width: 10,
                height: 10,
                rotate: 0,
                blank: false,
            }],
            error: None,
            profile: "p".into(),
            cancelled: false,
        };
        let view = |id| QuickView {
            result: scan(id),
            name: String::new(),
            targets: String::new(),
            profile: String::new(),
            format: Format::Pdf,
            ocr: true,
            drop_blank: true,
            ask: false,
            offer: Vec::new(),
            parts: vec![1],
            note: None,
            automatic: false,
            docs: Vec::new(),
            profiles: Vec::new(),
            choices: Vec::new(),
            saved: None,
            collecting: false,
            direct: false,
            timeout_secs: 0,
            saving: false,
        };
        let mut q = None;
        assert_eq!(put_quick(&mut q, view(1)), None);
        // the earlier one waits for the user: it goes to the main window
        assert_eq!(put_quick(&mut q, view(2)), Some(scan(1)));
        // it is being saved: it stays, the new one goes there
        q.as_mut().unwrap().saving = true;
        assert_eq!(put_quick(&mut q, view(3)), Some(scan(3)));
        assert_eq!(q.unwrap().result, scan(2));
    }

    #[test]
    fn only_what_asks_nobody_is_saved_behind_the_next_scan() {
        use super::{AfterButton, ScanResult, Settings, saves_behind};
        let page = lectoscan_app::core::PageInfo {
            keep: None,
            id: 1,
            sheet: 1,
            side: "front",
            width: 10,
            height: 10,
            rotate: 0,
            blank: false,
        };
        let scan = ScanResult {
            pages: vec![page],
            error: None,
            profile: "p".into(),
            cancelled: false,
        };
        let mut s = Settings {
            after_button: AfterButton::SaveDirectly,
            ..Settings::default()
        };
        assert!(saves_behind(&s, &scan));
        // stopped early or empty: the window says so
        let stopped = ScanResult {
            error: Some("jam".into()),
            ..scan.clone()
        };
        let empty = ScanResult {
            pages: Vec::new(),
            ..scan.clone()
        };
        assert!(!saves_behind(&s, &stopped) && !saves_behind(&s, &empty));
        for shown in [AfterButton::SmallWindow, AfterButton::MainWindow] {
            s.after_button = shown;
            assert!(!saves_behind(&s, &scan));
        }
    }

    #[test]
    fn stacks_to_print_are_asked_about_together_until_answered() {
        use super::{PrintDoc, ToPrint};
        let doc = |f: &str, pages| PrintDoc {
            files: vec![f.into()],
            pages,
        };
        let mut wait = ToPrint::default();
        assert_eq!(wait.add(vec![doc("a", 2)]), [doc("a", 2)]);
        // the next stack came before anybody answered, one that is not printed as well
        assert_eq!(wait.add(vec![doc("b", 1)]).len(), 2);
        assert_eq!(wait.add(Vec::new()).len(), 2);
        // answered for what the window showed; a third came meanwhile
        wait.add(vec![doc("c", 5)]);
        wait.answered(&["a".into(), "b".into()]);
        assert_eq!(wait.add(Vec::new()), [doc("c", 5)]);
    }

    #[test]
    fn only_saved_scans_and_folders_are_opened() {
        // the window may only open what Lectoscan saves: never a program, a link or a switch of
        // the file manager, even if a script in the window were not ours
        let dir = std::env::temp_dir().join(format!("lectoscan-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Ordner.pdf")).unwrap();
        for name in ["Brief.pdf", "Seite_01.JPG", "Werkzeug.exe", "Brief.pdf.lnk"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let file = |name: &str| super::openable(&dir.join(name).display().to_string(), false);
        assert!(file("Brief.pdf"));
        assert!(file("Seite_01.JPG"));
        assert!(!file("Werkzeug.exe"));
        assert!(!file("Brief.pdf.lnk"));
        assert!(!file("fehlt.pdf"), "missing");
        assert!(!file("Ordner.pdf"), "a folder is no scan");
        let folder = |p: &str| super::openable(p, true);
        assert!(folder(&dir.display().to_string()));
        assert!(!folder(&dir.join("Brief.pdf").display().to_string()));
        assert!(!folder(&dir.join("fehlt").display().to_string()));
        for odd in [
            "https://example.com/x.pdf",
            "/select,C:\\x.pdf",
            "",
            "-x.pdf",
        ] {
            assert!(!super::openable(odd, false), "{odd}");
            assert!(!super::openable(odd, true), "{odd}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_real_builds_touch_the_autostart_entry() {
        // a build with the test scanner must leave the installed app's entry alone
        assert_eq!(super::TOUCHES_AUTOSTART, !cfg!(feature = "fake"));
    }

    #[test]
    fn the_installer_speaks_english_and_german() {
        // NSIS picks the system's language; any other system gets the first one, English
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let nsis = &conf["bundle"]["windows"]["nsis"];
        assert_eq!(nsis["languages"], serde_json::json!(["English", "German"]));
        assert_eq!(nsis["displayLanguageSelector"], false);
        // both custom files define the same texts
        let names = |text: &str, lang: &str| -> Vec<String> {
            text.lines()
                .filter(|l| l.starts_with("LangString "))
                .map(|l| {
                    assert!(l.contains(lang), "{l}");
                    l.split_whitespace().nth(1).unwrap_or("").to_owned()
                })
                .collect()
        };
        let de = names(include_str!("../windows/German.nsh"), "${LANG_GERMAN}");
        let en = names(include_str!("../windows/English.nsh"), "${LANG_ENGLISH}");
        assert_eq!(de, en);
        assert!(de.len() > 20);
        for (lang, file) in [
            ("German", "windows/German.nsh"),
            ("English", "windows/English.nsh"),
        ] {
            assert_eq!(nsis["customLanguageFiles"][lang], file);
        }
    }

    #[test]
    fn the_package_texts_are_english() {
        // shortDescription becomes the .desktop Comment and the package summary, longDescription
        // the package description: one text for everyone, so plain English
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        for key in ["shortDescription", "longDescription"] {
            let text = conf["bundle"][key].as_str().unwrap();
            assert!(text.is_ascii(), "{key}: {text}");
            for german in [" mit ", " und ", " über ", "Scannen", "WLAN", "Seiten"] {
                assert!(!text.contains(german), "{key}: {text}");
            }
            assert!(text.contains("ScanSnap"), "{key}: {text}");
        }
    }

    #[test]
    fn the_installer_asks_before_installing_webview2() {
        // Tauri's own WebView2 step runs before every hook and cannot ask, so it is off and the
        // pre-install hook does the job
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let windows = &conf["bundle"]["windows"];
        assert_eq!(
            windows["webviewInstallMode"],
            serde_json::json!({ "type": "skip" })
        );
        assert_eq!(windows["nsis"]["installerHooks"], "windows/hooks.nsh");
        let hooks = include_str!("../windows/hooks.nsh");
        assert!(hooks.contains("!macro NSIS_HOOK_PREINSTALL"), "{hooks}");
        assert!(hooks.contains("MB_YESNO"), "{hooks}");
        assert!(hooks.contains("$UpdateMode"), "an update never installs it");
        // every text the hook shows exists in both language files
        let keys: Vec<&str> = hooks
            .split("$(")
            .skip(1)
            .filter_map(|rest| rest.split(')').next())
            .collect();
        assert!(keys.len() >= 4, "{keys:?}");
        for key in keys {
            for file in [
                include_str!("../windows/German.nsh"),
                include_str!("../windows/English.nsh"),
            ] {
                assert!(file.contains(&format!("LangString {key} ")), "{key}");
            }
        }
    }
}
