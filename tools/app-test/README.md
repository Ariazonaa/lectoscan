# App test without a scanner

Build with the built-in test scanner: `cargo build -p onyxscan-desktop --features fake`.

Environment for `onyxscan-app.exe`:

- `ONYXSCAN_FAKE=1` – talk to the in-process test scanner instead of the iX1600
- `ONYXSCAN_FAKE_IMAGES=<folder>` – JPEGs delivered as pages (`cargo run -p onyxscan-cli
  --example test-pages -- simple <folder>` makes six numbered ones, `scans` eight made-up scans)
- `ONYXSCAN_FAKE_PAIRED=1` – Onyxscan is already selected on the "panel"
- `ONYXSCAN_FAKE_AUTOSELECT=1` – the "person at the scanner" selects Onyxscan 3 s after pairing
- `APPDATA=<folder>` – keep settings and identity away from the real ones
- `ONYXSCAN_FAKE_OCR_MISSING=<tag>,<tag>` – the settings report these languages (e.g. `fr-FR`) as
  without text recognition, to see the hint on a machine that has them all
- `ONYXSCAN_FAKE_SSHOME_DIR=<folder>` – programs whose file lies directly in this folder count as
  ScanSnap Home (start e.g. a copy of `ping.exe` named `PfuSshMain.exe` there); never the real one
- PDF passwords of profiles stay in memory with `ONYXSCAN_FAKE` (never in the system's credential
  store); `ONYXSCAN_FAKE_KEYRING_BROKEN=1` makes the store unreachable, to see its messages
- `ONYXSCAN_FAKE_SSHOME_PROFILES=<file>` – "Aus ScanSnap Home übernehmen" reads this
  `PfuSsHome.xml` (made-up profiles) instead of the installed ScanSnap Home's

A running Onyxscan (the installed one) takes over every further start (single instance, by the
app identifier). To test next to it, build the test app with its own identifier and target folder:
`TAURI_CONFIG='{"identifier":"app.onyxscan.test"}' CARGO_TARGET_DIR=target/app-test cargo build
-p onyxscan-desktop --features fake`; its WebView2 data then lands in `%LOCALAPPDATA%\app.onyxscan.test`
(delete it afterwards).

Language: the windows follow the system language unless `settings.json` says `"language": "de"`
or `"en"`; switching in the settings reloads the open windows.

Driving the window:

- On the PC: `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333`, then
  `node cdp.mjs 9333 steps.json` (click, eval, wait, screenshot; `dev_fake` steers the test scanner:
  `pages`, `button`, `jam`, `slow` (each sheet is fed only after `n` ms), `drop` (the connection
  drops while the `n`-th next sheet is read), `select`, `deselect`, `busy`, `free`, `noprofile`;
  `busy` and `noprofile` show after the next connect, e.g. `invoke('test_connection')`). The main
  window's page is `{"page":"=http://tauri.localhost/"}`. `invoke('dev_tray_texts')` returns the tray
  menu's texts as Windows holds them (to check a language switch).
- Several test apps at once: give each its own identifier and debug port. Test apps with the same
  identifier share one WebView2 browser (single instance), and a port already taken by another
  WebView2 is silently shared, so the driver may reach another app's page; check the owner with
  `Get-NetTCPConnection -State Listen -LocalPort <port>`.
- Never run window-opening test apps (load tests, repeated open/close) on someone's working desktop:
  the windows pop up and take the focus. Use Windows Sandbox or a Linux VM with Xvfb.
- In Windows Sandbox the debug port stays closed; `ui.ps1` clicks through UI Automation instead
  (`steps.txt`). The sandbox has WebView2 only as a folder, not registered: `start-app.cmd` points
  `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER` at it.
- `{"cdp":"Emulation.setDeviceMetricsOverride","params":{...}}` sends any DevTools command, e.g. a
  fixed 1280 x 840 viewport at scale 1, so screenshots do not depend on the display scaling.

README screenshots (`docs/screenshots`), all from `screenshots/`:

1. Pages: `cargo run -p onyxscan-cli --example test-pages -- scans <pages>` writes eight made-up
   scans (invoice with blank backs, receipt, business card; 150 dpi, slightly askew on the grey
   feeder). Its fonts are bundled (`tools/onyxscan-cli/examples/test-pages/fonts`), so it runs
   on the PC as it is.
2. Test build with its own identifier (another test app may be running with `app.onyxscan.test`):
   `TAURI_CONFIG='{"identifier":"app.onyxscan.shots"}' CARGO_TARGET_DIR=target/app-test cargo
   build -p onyxscan-desktop --features fake`.
3. In Git Bash: `bash tools/app-test/screenshots/shoot.sh target/app-test/debug/onyxscan-app.exe
   <pages> <out>`. It starts the app twice (German, English) with a temporary app folder holding a
   made-up identity and `settings-de.json` / `settings-en.json` (folders like `D:\Scans\Dokumente`,
   nothing is saved there), the ScanSnap Home file `PfuSsHome.xml`, and runs `steps-de.json` /
   `steps-en.json`; the last step quits the app. `PORT` changes the debug port (default 9347).
4. Look at every picture (nothing cut off, no test texts), shrink them losslessly in a container
   (`optipng -o5 -strip all`; each stays under about 300 KB; `pngquant` shifts the colours) and
   copy them to `docs/screenshots`. Delete `%LOCALAPPDATA%\app.onyxscan.shots` afterwards
   (WebView2 data of the test app).

Stress tests:

- Core (`crates/onyxscan-app/tests/stress.rs`): many scans of one to five sheets with blank backs,
  saved as PDF or JPEG or discarded, profile switches, paper jams, a connection dropping in the
  middle of a sheet, button scans while a PC scan runs, several tasks scanning at once. The test
  scanner tags every page (`FakeHandle::tag_pages`), so each one is found again in the saved
  files: every delivered page is saved once in the right file and order or still held, and after
  saving and discarding `Core::held_pages()` is 0. The short variants run with `cargo test`; the
  long ones (600 scans, about a minute) with
  `cargo test -p onyxscan-app --test stress -- --ignored --nocapture`.
- App under load (`load.mjs`, `proc.ps1`): a release test build with its own identifier (not
  `app.onyxscan.test` when someone else may test at the same time) and its own `APPDATA` holding
  `Onyxscan\settings.json` with `"folder"` (else the PDFs land in the real `Documents\Scans`),
  `"autostart": false` and `"update_check": false`, plus an `identity.json`. Start it with
  `ONYXSCAN_FAKE=1`, `ONYXSCAN_FAKE_PAIRED=1`, `ONYXSCAN_FAKE_IMAGES` and the debug port, then,
  in the same environment (the driver starts the program again to reopen the window, and that
  start must see the test `APPDATA`):
  `node load.mjs <port> <pid> <exe> --cycles 200 --reopen 5 --measure 20`. Each cycle scans one
  to five sheets and saves them; every 5 cycles the main window is closed (as with its X button)
  and opened again; every 20 cycles the private memory of the app and its WebView2 processes is
  printed. `--close-while-scanning` closes the window in the middle of a slow scan and expects the
  pages in the reopened window; `--no-scan` only opens and closes the window. Count the pages in
  the PDFs afterwards (`/Count`). Don't call `settings_set` from a test build: it switches the
  autostart entry, which has the same name as the installed Onyxscan's. The test windows pop up
  and take the focus: run it only on a PC nobody works at. Measured 2026-12 (release build, six
  pages per cycle at most, window reopened every 5 cycles): WebView2 stays at 240-265 MB while the
  window is open; the app process grows to about 35-40 MB with text recognition and levels off
  at about 14 MB without it (Windows OCR keeps its own memory).

Installer in Windows Sandbox:

- Without `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER` the app shows its "WebView2 fehlt" message: the way to
  see it. The sandbox is the "WebView2 missing" case: the installer asks first
  (`src-tauri/windows/hooks.nsh`); with No, or with Yes and networking disabled, it still installs
  Onyxscan. Silent (`/S`) it asks nothing and tries the download.
- With networking the WebView2 bootstrapper downloads, but Microsoft's installer then fails
  ("Could not create temporary path", `C:\Windows\SystemTemp\msedge_installer.log`): the sandbox's
  `EdgeWebView` folder is write-protected. To test the rest, register the existing folder as System
  (`HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}`
  value `pv` = folder version, and `...\ClientState\{same GUID}` value `EBWebView` = full path of
  the version folder); `pv` alone makes the installer skip WebView2, the app needs `EBWebView` too.
- Disable the sandbox's network adapter before starting the real build (`Disable-NetAdapter` as
  System; the firewall's block-outbound policy did not stop traffic there).
- Message boxes and NSIS buttons are UI Automation panes without Invoke: click them with the mouse
  at the element's centre.