# App test without a scanner

Build with the built-in test scanner: `cargo build -p lectoscan-desktop --features fake`.

Environment for `lectoscan-app.exe`:

- `LECTOSCAN_FAKE=1` – talk to the in-process test scanner instead of the iX1600
- `LECTOSCAN_FAKE_MODEL=ix1500` – the test scanner plays an iX1500 (Scan button as a UDP notice;
  the app turns an iX1500's pages by 180°, so `LECTOSCAN_FAKE_IMAGES` pages show upside down; see
  `lectoscan_net::fake::FakeModel`)
- `LECTOSCAN_FAKE_MODEL=ix2500` – the test scanner plays an iX2500: HTTPS with a test certificate,
  the "touch panel" approves pairing after two seconds (`LECTOSCAN_FAKE_APPROVAL=deny` denies it),
  another computer is selected on the panel unless `LECTOSCAN_FAKE_PAIRED` is set;
  `LECTOSCAN_FAKE_AUTOSELECT=1` selects Lectoscan 3 s after its profile arrived. `dev_fake`
  actions `select2500`, `other2500` and `cert 1` (the scanner shows another certificate)
- `LECTOSCAN_FAKE_MODEL=ix1300` – the test scanner plays an iX1300 (newer `VENS` layout, Scan button
  as a trigger datagram, pages turned by 180°); `LECTOSCAN_FAKE_NO_HOST_ID=1` as one never set up
  with ScanSnap Home (the setup then asks for that)
- `LECTOSCAN_FAKE_MODEL=ix500` or `ix100` – the test scanner plays an iX500 or iX100 (the older
  `VENS` dialect): no panel, the factory Wi-Fi password `0005` / `0010`, or the one in
  `LECTOSCAN_FAKE_PASSWORD` (then the setup asks for it); pages turned by 180 degrees as with the
  iX1500; the iX100 scans one side and waits 30 s for the next sheet. `dev_fake` actions
  `poweroff500`, `busy500`, `free500`
- `LECTOSCAN_FAKE_IMAGES=<folder>` – JPEGs delivered as pages (`cargo run -p lectoscan-cli
  --example test-pages -- simple <folder>` makes six numbered ones, `scans` eight made-up scans)
- `LECTOSCAN_FAKE_REFILL=1,2,3,4,5` – the feeder holds the first count of sheets and, after every
  scan, the next one, cycling (for load tests that cannot call `dev_fake`, e.g. `load.ps1`)
- `LECTOSCAN_FAKE_PAIRED=1` – Lectoscan is already selected on the "panel"
- `LECTOSCAN_FAKE_AUTOSELECT=1` – the "person at the scanner" selects Lectoscan 3 s after pairing
- `APPDATA=<folder>` – keep settings and identity away from the real ones
- `LECTOSCAN_FAKE_OCR_MISSING=<tag>,<tag>` – the settings report these languages (e.g. `fr-FR`) as
  without text recognition, to see the hint on a machine that has them all
- `LECTOSCAN_FAKE_SSHOME_DIR=<folder>` – programs whose file lies directly in this folder count as
  ScanSnap Home (start e.g. a copy of `ping.exe` named `PfuSshMain.exe` there); never the real one
- PDF passwords of profiles stay in memory with `LECTOSCAN_FAKE` (never in the system's credential
  store); `LECTOSCAN_FAKE_KEYRING_BROKEN=1` makes the store unreachable, to see its messages
- `LECTOSCAN_FAKE_SSHOME_PROFILES=<file>` – "Aus ScanSnap Home übernehmen" reads this
  `PfuSsHome.xml` (made-up profiles) instead of the installed ScanSnap Home's
- `LECTOSCAN_FAKE_CONTROL=<folder>` – steering without the debug port (Windows Sandbox): the app
  reads every `<id>.cmd` file appearing there (one line; `<id>` of letters, digits, `-`, `_`),
  deletes it and writes the answer to `<id>.done`. `fake <action> [n] [text]` is `dev_fake`
  (answer `ok` or `error: ...`); `eval <window> <expression>` evaluates a JavaScript expression in
  the window `main` or `quick`, awaits it if it is a promise, and answers its value as JSON
  (`error: no window quick` while that window is not open). Write the file under another name
  first and rename it, so the app never reads half a line

A running Lectoscan (the installed one) takes over every further start (single instance, by the
app identifier). To test next to it, build the test app with its own identifier and target folder:
`TAURI_CONFIG='{"identifier":"app.lectoscan.test"}' CARGO_TARGET_DIR=target/app-test cargo build
-p lectoscan-desktop --features fake`; its WebView2 data then lands in `%LOCALAPPDATA%\app.lectoscan.test`
(delete it afterwards).

Language: the windows follow the system language unless `settings.json` says `"language": "de"`
or `"en"`; switching in the settings reloads the open windows.

Driving the window:

- On the PC: `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333`, then
  `node cdp.mjs 9333 steps.json` (click, eval, wait, screenshot; `dev_fake` steers the test scanner:
  `pages`, `button`, `jam`, `double` (the `n`-th next sheet is pulled in together with the one
  behind it: a double feed while the profile detects them), `overlap` (the `n`-th next sheet
  overlaps: it is read to the end and the status reports it, as on the iX1600), `slow` (each sheet is fed only after `n` ms), `drop` (the connection
  drops while the `n`-th next sheet is read), `select`, `deselect`, `busy`, `free`, `noprofile`,
  `panel` (`text`: the `panel_id` of the profile chosen on the panel, which the next Scan button
  press uses), `counters` (the page counters read at the next connect or scan are all `n`, e.g.
  `190000` for the roller set reminder); `busy` and `noprofile` show after the next connect, e.g. `invoke('test_connection')`). The main
  window's page is `{"page":"=http://tauri.localhost/"}`. `invoke('dev_tray_texts')` returns the tray
  menu's texts as Windows holds them (to check a language switch).
- Several test apps at once: give each its own identifier and debug port. Test apps with the same
  identifier share one WebView2 browser (single instance), and a port already taken by another
  WebView2 is silently shared, so the driver may reach another app's page; check the owner with
  `Get-NetTCPConnection -State Listen -LocalPort <port>`.
- Never run window-opening test apps (load tests, repeated open/close) on someone's working desktop:
  the windows pop up and take the focus. Use Windows Sandbox or a Linux VM with Xvfb.
- In Windows Sandbox the debug port stays closed; `ui.ps1` clicks through UI Automation instead
  (`steps.txt`), and `LECTOSCAN_FAKE_CONTROL` runs JavaScript in the windows (as
  `screenshots/sandbox-shots.ps1` does). The sandbox has WebView2 only as a folder, not
  registered: `start-app.cmd` points `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER` at it.
- Screenshots in the sandbox: copy the window from the screen (`Graphics.CopyFromScreen`).
  `PrintWindow` waits for the app's window thread, and after it the app sometimes stopped
  answering.
- `{"cdp":"Emulation.setDeviceMetricsOverride","params":{...}}` sends any DevTools command, e.g. a
  fixed 1280 x 840 viewport at scale 1, so screenshots do not depend on the display scaling.

Without the app: `mock/after-save.mjs` loads the windows' pages in headless Chromium with a
made-up app interface (`mock/settings.json`, synthetic) and checks the buttons after saving
(show in folder, open with, e-mail, print with its question), the profile editor's choice and
the notification switch; nothing is opened, mailed or printed. It runs in the Playwright
container (see the comment at its top), so no window opens on the PC.
`mock/review.mjs` does the same for checking a scan before saving: the fields read from the
document (correcting one by keyboard, *Reset*, *Read again* in another language with its
progress, saving right after typing), the hints on the thumbnails with *Check marked pages*, and
the folded fields and the hint line of the small window.
`mock/shortcut-double-feed.mjs` checks the settings' scan shortcut (recording a press, a refused
or taken shortcut) and the profile editor's *Detect double feeds* switch the same way.
`mock/scan-wait.mjs` checks the waiting time before a scan: the countdown in both windows, *Scan now*,
cancelling, and the choice in the profile editor.
`mock/cancel.mjs` checks cancelling a running scan in both windows: one click, a second and a late
one, no page yet, pages kept, and the backs of a stack.
`mock/airscan.mjs` checks the AirScan card (off by default, on and off at once, a taken or wrong
port, not announced, each system's firewall hint); no server is started. In the app itself AirScan
listens on 127.0.0.1 only and announces nothing while the test scanner is on.
`mock/save-while-scanning.mjs` checks a stack that arrives while the main window saves the one before.

`mock/scanner-choice.mjs` checks choosing one of several ScanSnaps in the settings.

`mock/raw-scans.mjs` checks the card *Original scans* (off by default, what is kept and where,
deleting) and *Work on it again* in the recently saved list; nothing is scanned or deleted.
`mock/rescue.mjs` checks the notice about pages that were not saved when Lectoscan ended: opening them
and throwing them away. `mock/pdf-text.mjs` checks making a finished PDF searchable.
`mock/unsent.mjs` checks the list of documents a server or the NAS did not take yet, and what the
windows say after saving such a one.
`mock/webdav.mjs` checks a WebDAV server among a profile's targets (adding, what is missing, testing
the connection, saving, the password never shown again); nothing is sent anywhere.
`mock/scanner-folders.mjs` checks the card *Save without a computer* (hidden for other scanners, what is
missing, the password never shown again, a refusal by the scanner, deleting); nothing is sent anywhere.
`mock/sane.mjs` checks the card *Other scanners* (Linux: searching, choosing, back to the ScanSnap);
`mock/paddle.mjs` checks PaddleOCR in the settings (loading, a failed download, switching, deleting);
nothing is downloaded.
`mock/accent.mjs` checks that every theme keeps its contrast with any accent colour, and the choice in the
settings. `mock/glass.mjs` checks the hint that the scanner's glass may be dirty and its switch.
`mock/layout.mjs` checks the layout at the default window sizes in every language: the
buttons under the page stay on one line (also with *Keep it* and *Undo*), and the small window
asks for the height its fields and hints need (`quick_fit`), with Save in sight on a low screen.
`mock/a11y.mjs` checks the use without a mouse and with a screen reader in every theme: names of all
controls, contrast, and that a dialog keeps Tab, Delete and Escape to itself.
`web.mjs` does the same for the web interface, with the real service and its test scanner: it pairs,
scans, checks the pages, saves and turns pages, in dark, light and all languages.
`mock/appearance.mjs` draws the main window with pages and every tab of the settings in every theme,
every other view in black, glass and light (`ALL_VIEWS=1`: all of them in every theme), and checks
that the choice, the system's preference and a switch show at once, that the icon tools have names
and tooltips, that the keyboard's focus is visible, and that the smallest window holds everything.
For widths as on Windows, mount the PC's Segoe UI files (`C:\Windows\Fonts\segoeui*.ttf`,
`seguisb.ttf`, `SegUIVar.ttf`) read-only into the container's `/usr/share/fonts`; they stay
out of the repository.

README screenshots (`docs/screenshots`), all from `screenshots/`:

1. Pages: `cargo run -p lectoscan-cli --example test-pages -- scans <pages>` writes eight made-up
   scans (invoice with blank backs, receipt, business card; 150 dpi, slightly askew on the grey
   feeder). Its fonts are bundled (`tools/lectoscan-cli/examples/test-pages/fonts`), so it runs
   on the PC as it is.
2. Test build with its own identifier (another test app may be running with `app.lectoscan.test`):
   `TAURI_CONFIG='{"identifier":"app.lectoscan.shots"}' CARGO_TARGET_DIR=target/app-test cargo
   build -p lectoscan-desktop --features fake`.
3. Take them, in either way (both run `steps-de.json` and `steps-en.json`, each in a fresh
   temporary app folder holding a made-up identity, `settings-de.json` / `settings-en.json`
   (folders like `D:\Scans\Dokumente`, nothing is saved there) and the ScanSnap Home file
   `PfuSsHome.xml`):
   - In Windows Sandbox, so no window opens on the PC (Windows PowerShell or pwsh):
     `tools/app-test/screenshots/shoot-sandbox.ps1 -Exe target/app-test/release/lectoscan-app.exe
     -Pages <pages> -Out <out>` (a release build scans faster). It copies the build, the pages and
     `screenshots/` into a staging folder (`-Stage`, default `%TEMP%\lecto-shots-sandbox`), starts
     one sandbox with it as `C:\lecto` (networking off; refuses when a sandbox already runs) and
     waits up to `-TimeoutMinutes` (20) for `sandbox-shots.ps1` there. That one carries out the
     steps through `LECTOSCAN_FAKE_CONTROL` (`cdp` steps are skipped: the windows open at 1280 x 840
     and 460 x 540, the sandbox runs at 100 % scaling), copies the client area of the main or small
     window from the screen and shuts the sandbox down. The PC's text recognition files
     (`C:\Windows\OCR\<lang>\MsOcrRes.orp`) go along, so the app reads the letter there (the
     settings files choose `de-DE`, the language of the made-up pages). `<out>` gets the pictures,
     `shots.log` (`RESULT ok` at the end), `control-<lang>/control.log` (what the app received and
     answered) and `app-<lang>.log`. Do not open files in the staging folder while it runs (the
     sandbox writes them through the mapped folder). About three minutes.
   - On a PC nobody works at, in Git Bash: `bash tools/app-test/screenshots/shoot.sh
     target/app-test/release/lectoscan-app.exe <pages> <out>` drives the windows through the
     WebView2 debug port with `cdp.mjs`; the last step quits the app. `PORT` changes the debug port
     (default 9347). The windows pop up on that desktop.
   - When Windows Sandbox does not start: `mock/windows-shots.mjs` carries out the same steps files
     with the windows' pages in headless Chromium, a made-up app interface and the pages as the
     app's code prepares them. It runs in the Playwright container (see the comment at its top).
   The `mac-*` pictures always come from `mock/mac-shots.mjs`, without a Mac (see its comment).
   Per language: the main window after scanning the two-page invoice (`main-*`: pages cut, blank
   backs left out, the fields read from the letter), the same in the theme Glass (`main-glass-*`),
   its large page view (`editor-*`), the
   settings with the Scanner card (`settings-*`: the test scanner's sheet counter is set to
   48,210 for the roller set bar), the profile editor at "Save to" (`profile-editor-*`: two
   folders and Paperless-ngx), the ScanSnap Home import (`import-*`), and the small window after
   the Scan button, while it scans (`quick-scanning-*`, the test scanner feeds slowly) and with
   the receipt, whose profile asks where to save (`quick-*`).
4. Look at every picture (nothing cut off, no test texts), shrink them losslessly in a container
   (`optipng -o5 -strip all`; each stays under about 300 KB, Glass under 450 KB; `pngquant` shifts
   the colours) and
   copy them to `docs/screenshots` (`*-de.png`, `*-en.png`). After `shoot.sh` delete
   `%LOCALAPPDATA%\app.lectoscan.shots` (WebView2 data of the test app); the sandbox leaves nothing.

Demo animation (`docs/media`: `demo.webp` in the README, `demo.mp4` on the website, with the WebP
as fallback), about 20 seconds in English, looping:

1. Pages and test build as for the screenshots (steps 1 and 2).
2. Record in Windows Sandbox: `tools/app-test/screenshots/shoot-sandbox.ps1 -Demo -Exe
   target/app-test/release/lectoscan-app.exe -Pages <pages> -Out <out>`. The sandbox runs
   `demo-frames.ps1`: a made-up identity, `settings-en.json` with the folders below `C:\Scans`
   (the documents profile saving into its folder only: the sandbox reaches no Paperless-ngx), the
   invoice (`p01`-`p04`) at twice the size (300 dpi, as the profile says, so the pages take as long
   to prepare as real ones) with its second page upside down. The main window waits; the Scan
   button is pressed through `dev_fake` (first sheet after 1.8 s, the second right after it); the
   small window shows "Scanning ...", "Preparing pages (x of y)" and the pages; the name is typed,
   Save, "Saved"; then the PDF opens in Edge (dark, English) in the main window's place and
   "Musterwerke" is searched. Ten times a second the main window's visible frame (1282 x 872, title
   bar included) is copied from the sandbox's own screen into `<out>\frames` (`f*.png`,
   `frames.csv`); `marks.csv` notes when each step happened. The sandbox has neither text
   recognition nor Edge: `shoot-sandbox.ps1` hands it the PC's
   `C:\Windows\OCR\<lang>\MsOcrRes.orp` and with `-Demo` maps the PC's Edge program folder read-only as
   `C:\edge` (newer Edge keeps `msedge.exe` in `EdgeCore\<version>`). About two minutes;
   `demo.log` ends with `RESULT ok`.
   When Windows Sandbox does not start, `screenshots/demo-frames-linux.py` records the same steps with
   the real app on a virtual screen (Xvfb) in a Linux container, the PDF in Chromium. Build the app
   in the image of `packaging/linux/Dockerfile` (`cargo build --release -p lectoscan-desktop
   --features fake`, `TAURI_CONFIG` as above); run it in a `debian:bookworm` container with
   `libwebkit2gtk-4.1-0 libayatana-appindicator3-1 libxdo3 tesseract-ocr tesseract-ocr-deu
   tesseract-ocr-osd xvfb openbox xdotool x11-utils dbus dbus-x11 chromium python3 python3-pil`:
   `docker run --rm --shm-size=1g --network none -v <app>:/app/lectoscan-app:ro -v
   "$PWD/tools/app-test/screenshots:/film:ro" -v <pages>:/pages:ro -v <Segoe UI files>:/usr/share/fonts/segoe:ro
   -v <out>:/out <image> python3 /film/demo-frames-linux.py /app/lectoscan-app /pages /out`. About a
   minute; `demo.log` ends with `RESULT ok`.
3. Assemble in a throwaway container, e.g. on a Linux VM, with a folder holding `frames/`,
   `demo-assemble.py` and `fonts/` (from `tools/lectoscan-cli/examples/test-pages/fonts`):
   `docker run --rm -v <folder>:/w python:3.13-slim sh -c 'apt-get update -qq && apt-get install
   -y -qq --no-install-recommends ffmpeg >/dev/null && pip install -q pillow && python
   /w/demo-assemble.py /w/frames /w/out /w/fonts'`, then remove the image. It leaves out Edge's
   start and shortens the waits, zooms in on the small window (shown at its real size), adds a
   caption line per step and fades the end into the start: 960 x 708, 15 frames a second; the MP4
   (H.264) is about 0.4 MB, the WebP about 1.2 MB.
4. Look at every frame in `<out>/seq` (made-up data only, nothing but the test app and Edge),
   then copy `demo.mp4` and `demo.webp` to `docs/media`.

Stress tests:

- Core (`crates/lectoscan-app/tests/stress.rs`): many scans of one to five sheets with blank backs,
  saved as PDF or JPEG or discarded, profile switches, paper jams, a connection dropping in the
  middle of a sheet, button scans while a PC scan runs, several tasks scanning at once. The test
  scanner tags every page (`FakeHandle::tag_pages`), so each one is found again in the saved
  files: every delivered page is saved once in the right file and order or still held, and after
  saving and discarding `Core::held_pages()` is 0. The short variants run with `cargo test`; the
  long ones (600 scans, about a minute) with
  `cargo test -p lectoscan-app --test stress -- --ignored --nocapture`.
- App under load (`load.mjs`, `proc.ps1`): a release test build with its own identifier (not
  `app.lectoscan.test` when someone else may test at the same time) and its own `APPDATA` holding
  `Lectoscan\settings.json` with `"folder"` (else the PDFs land in the real `Documents\Scans`),
  `"autostart": false` and `"update_check": false`, plus an `identity.json`. Start it with
  `LECTOSCAN_FAKE=1`, `LECTOSCAN_FAKE_PAIRED=1`, `LECTOSCAN_FAKE_IMAGES` and the debug port, then,
  in the same environment (the driver starts the program again to reopen the window, and that
  start must see the test `APPDATA`):
  `node load.mjs <port> <pid> <exe> --cycles 200 --reopen 5 --measure 20`. Each cycle scans one
  to five sheets and saves them; every 5 cycles the main window is closed (as with its X button)
  and opened again; every 20 cycles the private memory of the app and its WebView2 processes is
  printed. `--close-while-scanning` closes the window in the middle of a slow scan and expects the
  pages in the reopened window; `--no-scan` only opens and closes the window. Count the pages in
  the PDFs afterwards (`/Count`). Don't call `settings_set` from a test build: it switches the
  autostart entry, which has the same name as the installed Lectoscan's. The test windows pop up
  and take the focus: run it only on a PC nobody works at. Measured 2026-12 (release build, six
  pages per cycle at most, window reopened every 5 cycles): WebView2 stays at 240-265 MB while the
  window is open; the app process grows to about 35-40 MB with text recognition and levels off
  at about 14 MB without it (Windows OCR keeps its own memory).
- App under load in Windows Sandbox (`load.ps1`, Windows PowerShell 5.1, no debug port): the same
  cycles through UI Automation, so no window opens on the PC. It makes its own app folder below
  `-Work` (made-up identity; `settings.json` with the PDFs in `<Work>\pdfs`, no autostart, no update
  check, German texts, `-NoOcr` for text recognition off), starts the program with the test scanner
  and `LECTOSCAN_FAKE_REFILL` (`-Sheets`, default 1-5 sheets in turn), and per cycle clicks
  "Scannen", waits for the thumbnails and "Als PDF speichern", then for "Gespeichert". It writes
  `memory.csv` (every `-Measure` cycles, after closing the window and after `-IdleSeconds` in the
  tray), `cycles.csv` (sheets, pages shown, PDF) and `load.log`, and at the end counts `/Count`
  and the text layers (`BT 3 Tr`) in the PDFs against the pages scanned. `-ThenOcrOff` afterwards
  switches text recognition off in the window of the same process and measures the tray again.
  Setup: a mapped folder holding a release test build with its own identifier
  (`TAURI_CONFIG='{"identifier":"app.lectoscan.load"}' CARGO_TARGET_DIR=target/app-load cargo build
  --release -p lectoscan-desktop --features fake`), the test pages and `load.ps1`; the `.wsb`
  `LogonCommand` runs it (`powershell -ExecutionPolicy Bypass -File C:\lecto\load.ps1 -Exe ...
  -Pages ... -Work C:\lecto\results\...`), networking can stay off. Do not read the result files
  from the PC with `tail -f` while it runs (it locks them; the script retries for 10 s). The sandbox
  has no text recognition (`OcrEngine.AvailableRecognizerLanguages` is empty and
  `Add-WindowsCapability` fails with 0x80072ee6): copy the PC's `C:\Windows\OCR\de-de\MsOcrRes.orp`
  into the mapped folder and, in the sandbox before the test, `takeown /f C:\Windows\OCR /a`,
  `icacls C:\Windows\OCR /grant *S-1-5-32-544:(OI)(CI)F` and copy it to `C:\Windows\OCR\de-de\`.
  Without it the test runs, but the PDFs carry no text layer and nothing about Windows OCR is
  measured. Measured 2026-12-14 in the sandbox (release build, 400 cycles of 1-5 sheets = 2400
  pages, window reopened 79 times, German Windows OCR): the app process with text recognition
  22 MB at cycle 20, 27 MB at 100, 30 MB at 200, then 30-33 MB up to 400 (about 3 MB per 100
  cycles at first, about 1 MB after cycle 200: it levels off); WebView2 147-157 MB while the window
  is open (less than on the PC) and gone once it is closed. In the tray after 3 minutes 31 MB;
  switched off in the same process 30 MB (Windows OCR keeps what it took); a fresh process without
  text recognition 14-17 MB under load and 16 MB in the tray. The 400 PDFs hold 2400 pages, as
  many as were shown and scanned, each with a text layer; no warnings in the app's log.

Installer in Windows Sandbox:

- Without `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER` the app shows its "WebView2 fehlt" message: the way to
  see it. The sandbox is the "WebView2 missing" case: the installer asks first
  (`src-tauri/windows/hooks.nsh`); with No, or with Yes and networking disabled, it still installs
  Lectoscan. Silent (`/S`) it asks nothing and tries the download.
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