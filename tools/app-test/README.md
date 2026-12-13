# App test without a scanner

Build with the built-in test scanner: `cargo build -p onyxscan-desktop --features fake`.

Environment for `onyxscan-app.exe`:

- `ONYXSCAN_FAKE=1` – talk to the in-process test scanner instead of the iX1600
- `ONYXSCAN_FAKE_IMAGES=<folder>` – JPEGs delivered as pages (`python pages.py <folder>` makes six)
- `ONYXSCAN_FAKE_PAIRED=1` – Onyxscan is already selected on the "panel"
- `ONYXSCAN_FAKE_AUTOSELECT=1` – the "person at the scanner" selects Onyxscan 3 s after pairing
- `APPDATA=<folder>` – keep settings and identity away from the real ones
- `ONYXSCAN_FAKE_OCR_MISSING=<tag>,<tag>` – the settings report these languages (e.g. `fr-FR`) as
  without text recognition, to see the hint on a machine that has them all
- `ONYXSCAN_FAKE_SSHOME_DIR=<folder>` – programs whose file lies directly in this folder count as
  ScanSnap Home (start e.g. a copy of `ping.exe` named `PfuSshMain.exe` there); never the real one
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
  `pages`, `button`, `jam`, `select`, `deselect`, `busy`, `free`, `noprofile`; `busy` and
  `noprofile` show after the next connect, e.g. `invoke('test_connection')`). The main window's
  page is `{"page":"=http://tauri.localhost/"}`. `invoke('dev_tray_texts')` returns the tray
  menu's texts as Windows holds them (to check a language switch).
- Several test apps at once: give each its own identifier and debug port. Test apps with the same
  identifier share one WebView2 browser (single instance), and a port already taken by another
  WebView2 is silently shared, so the driver may reach another app's page; check the owner with
  `Get-NetTCPConnection -State Listen -LocalPort <port>`.
- In Windows Sandbox the debug port stays closed; `ui.ps1` clicks through UI Automation instead
  (`steps.txt`). The sandbox has WebView2 only as a folder, not registered: `start-app.cmd` points
  `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER` at it.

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