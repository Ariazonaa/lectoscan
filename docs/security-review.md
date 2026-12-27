# Security review

What was checked, what was fixed and what was judged safe, and why. Findings are ordered by
severity. Each part has its own heading.

## App: updater, PDF encryption, password store, save paths, Tauri surface

Reviewed 2026-12-15 on branch `secapp` (Tauri 2.13.0, tauri-plugin-updater 2.14.1, Tauri CLI
2.13.0, keyring 4.2, roxmltree 0.21.3). Outside checks ran in throwaway containers: qpdf 12.2.0,
Poppler 25.03, MuPDF 1.25.1, cargo-deny 0.22.3 (advisories, bans, licences, sources: ok).

### Fixed

**Medium: an older installer could be passed off as a new version.** `latest.json` is not signed;
the signature covers only the installer. Anyone able to change the release's `latest.json` (a
leaked token, a compromised build job, a mistake in a draft) could announce a high version number
and point it at an older, genuinely signed installer: the app would install a downgrade. Now
`plugins.updater.requireSignedVersion` is on, so the version inside the signature's trusted
comment must match the announced one. The Tauri CLI in `package-lock.json` (2.13.0) writes that
version when `tauri build` signs (checked with `tauri signer sign --app-version`: the trusted
comment reads `timestamp:… file:… version:1.2.3`, tab-separated). The release job refuses to draft a release
whose `.sig` files lack `version:<tag version>`, and the app shows such an update as "signature
does not match". Tests: `updater::tests`.

**Medium: the release workflow gave every job a write token.** `permissions: contents: write`
applied to all jobs, including those that run third-party code (`cargo install`, `npm ci`, the
build scripts of all crates), and `actions/checkout` left the token in `.git/config`; actions were
referenced by movable tags (`@v4`). A compromised dependency or action could have rewritten
releases or tags. Now the default is `contents: read`, only the release job may write, checkouts
keep no token, and every action is pinned by commit SHA (the same v4 versions as before; `pages.yml`
and `pdfa.yml` were already pinned). A test checks all three workflows.

**Low: file names that are Windows device names.** A name (typed or from a pattern) such as `NUL`,
`CON`, `COM1` or `LPT1` became `NUL.pdf`; Windows 10 opens that as the device, the write
"succeeds" and the scan is discarded. Windows 11 (checked on build 26300) creates a normal file,
only a bare `NUL` is the device. `files::write_new` now puts `_` after such a name (`NUL_.pdf`,
`con_.alt.pdf`), on every system, so the files also survive being copied to Windows.

**Low (defence in depth): "Open" handed any string to the file manager.** `open_file` and
`open_folder` passed the path from the window straight to `explorer` / `xdg-open`, which also
start programs (`.exe`, `.lnk`), open web addresses and take switches. Only a script running in
the window could use this, and none can get there (see Tauri surface). Now only absolute paths of
existing folders, or of existing `.pdf` / `.jpg` / `.jpeg` files, are opened.

### Judged safe

**Updater**

- The signature check cannot be skipped: the plugin verifies the minisign signature against the
  public key compiled in from `tauri.conf.json` after downloading and again in `install`; the app
  never calls anything else. A test build's `LECTOSCAN_UPDATE_URL` exists only with the `fake`
  feature (never in releases); plain http needs a debug build or a `--config` override.
- The endpoint is https only (the plugin rejects other endpoints when reading the config; a test
  asserts the endpoint, the key, and that no `dangerous…` option or `allowDowngrades` is set).
- A forged `latest.json`: another download URL fails the signature; an older or equal version is
  never offered (`version > current`); a missing or broken signature is a parse or signature
  error; an old signature paired with a new version number fails the signed version (above). The
  release notes from it are shown with `textContent`, never as HTML.
- The quiet NSIS install: the installer is written to a new random folder in the user's `%TEMP%`
  only after verification and started with arguments from the config and the app's own command
  line (`/S /UPDATE …`); nothing from `latest.json` reaches the command line. Lectoscan installs
  per user, so the short window between writing and starting the file is no privilege boundary.
- The backup before an update (`update_backup.rs`) copies `settings.json`, `identity.json` and
  `scanner.json` into `%APPDATA%\Lectoscan\backups\vor-update-<time>-<version>`; the version is
  the running app's, not taken from `latest.json`; the folder inherits the user's AppData
  permissions; the newest three are kept.
- The WebView2 step in `windows/hooks.nsh` downloads Microsoft's bootstrapper exactly as Tauri's
  own step does, never during an update, and runs it as the current user. Residual: like Tauri,
  it does not check the bootstrapper's Authenticode signature.
- Release workflow: only tag pushes trigger it (no `pull_request`), the release stays a draft
  until published by hand, artifacts move only between jobs of the same run.

**PDF encryption** (`pdf_crypt.rs`, `pdf.rs`)

- AES-256, `/V 5 /R 6`, `/AESV3` for streams and strings: Algorithm 2.B (64+ rounds, the
  modulo-3 choice of SHA-256/384/512, the end condition) matches ISO 32000-2 and a qpdf test
  vector; Algorithms 8 and 9 (`/U`, `/UE`, `/O` bound to `/U`, `/OE`), Algorithm 10 (`/Perms`:
  `/P` little-endian, `0xFF` × 4, `T` for `/EncryptMetadata true`, `adb`, 4 random bytes, one AES
  block).
- Randomness: file key, salts, owner password and the `/Perms` filler come from the operating
  system (`getrandom`); without it the save fails, it never writes an unprotected file.
- Initialisation vectors: SHA-256(file key, `iv`, counter), first 16 bytes. Every vector is
  unique within the file and, with a fresh random key per file, unpredictable to anyone without
  the key, which is what CBC needs. The vectors are public, and SHA-256's preimage resistance
  keeps the key out of them. Random vectors would be equally fine; no change.
- Nothing in clear: no XMP and no output intent in protected files, the document information
  strings (title, dates, programs) and the text layer are encrypted, there are no thumbnails, the
  file ID is a hash of the encrypted bytes. Checked on the files: no text, title, producer, date
  or XMP in clear; qpdf reports `R = 6`, AESv3 for streams, strings and file, no syntax errors;
  only the right password opens them in qpdf, Poppler and MuPDF; `pdftotext` reads the text layer.
- Passwords: UTF-8, cut to 127 bytes at a character boundary, empty refused. The owner password is
  16 random bytes as hex, never shown; all permissions are granted on purpose. Nothing compares a
  password in the app (readers check it), so constant-time comparison does not apply.
- SASLprep: the writer uses the password's UTF-8 bytes as typed, like qpdf 12.2 (which writes the
  same way), Poppler 25.03 and MuPDF 1.25: a file written with `Passwort²` opens with `Passwort²`
  in all three, not with `Passwort2`. See open points for Acrobat.

**Password store** (`secrets.rs`, keyring)

- PDF passwords live in the system's credential store (Windows Credential Manager, Secret
  Service), service `Lectoscan`, account `pdf-password:<profile id>`. The window sends a new
  password only with `profile_save`; no command returns it (`profile_has_password` answers yes or
  no). It is not in `settings.json`, the log, the backup file or the diagnostics ("Diagnose
  speichern" writes only "PDF with password" per profile); `tests/pdf_password.rs` checks all of
  these.
- It is deleted when its profile is deleted, switched to PDF/A, or replaced by an import or a
  backup (after every settings change).
- When the store fails, saving fails with a plain message and the pages stay; a protected profile
  never writes an unprotected PDF. The in-memory store exists only in tests and `fake` builds.
- Residual: generic credentials can be read by any program running as the same user (true of
  every app using the Credential Manager). A password stored right before saving the settings
  fails stays as an unused entry.

**Save paths and names** (`core.rs`, `files.rs`, `scansnap_profiles.rs`)

- File names: `< > : " / \ | ? *` become `_` (pattern names also control characters), so a name
  can neither leave its folder (`..` stays part of the name) nor reach an alternate data stream;
  the extension is always added. Too long names fail with the system's message and the pages
  stay.
- Never overwriting: files are created with `create_new` (`O_EXCL` / `CREATE_NEW`), which fails
  on an existing file or a symbolic link at that path, and counts on (`-2`, next `{nr}`).
- Folders are the user's choice (dialog, profile); writing there is the point. ScanSnap Home
  import: absolute folders are taken as they are, relative ones are joined to ScanSnap Home's
  home folder (`..` possible). `PfuSsHome.xml` is the user's own file in `%APPDATA%`; whoever can
  change it can already write anywhere the user can, and the import shows each profile before it
  is taken over.
- roxmltree refuses any DTD by default: no external entities (XXE), no entity expansion (test
  `a_file_with_a_dtd_is_refused`). The file has no size limit; it is a local file of the same
  user.

**Tauri surface**

- Capabilities: `core:default` only, for the windows `main` and `quick`. No file system, shell,
  HTTP, dialog, updater or autostart permissions for scripts; the app's own commands are reached
  only from its local pages (`frontendDist`), no remote page gets IPC.
- CSP: `default-src 'self'` (no inline or remote scripts), images also from `page:` and `data:`.
  Texts from outside (release notes, profile names, imported notes, errors) are set with
  `textContent`; `innerHTML` is only used with fixed markup.
- Commands that take a path or folder from the window: `save_pdf` (the folder the user picked),
  `backup_import` (the file picked in the dialog before), `open_file` / `open_folder` (now checked,
  above). `backup_save`, `backup_pick` and `diag_save` take a path only in `fake` builds; real
  builds always ask with a dialog.
- `page://` (`http://page.localhost` on Windows): the path is parsed as a page number and looked
  up in memory; no file is read, so there is nothing to traverse. `Access-Control-Allow-Origin: *`
  is harmless: only the app's own web views resolve this scheme.

### Open points

- Acrobat: the PDF 2.0 standard asks readers to apply SASLprep to passwords. If Acrobat does, a
  password with compatibility characters (`²`, `³`, `µ`, `´`, a no-break space) would not open the
  file there. Not tested (no Acrobat at hand): try a profile with `Passwort²` in Acrobat Reader.
  If it fails, the profile editor should refuse such characters (qpdf, Poppler and MuPDF agree
  with the current behaviour).
- The signing key is in the environment of `tauri build`, which also runs the build scripts of all
  crates. Building unsigned and signing in a separate job (`tauri signer sign --app-version`) would
  keep it away from them; this needs a release run to test.
- The windows only use `invoke` and `listen`: the capabilities could shrink from `core:default` to
  `core:event:default`, and the CSP could add `base-uri 'none'; form-action 'none'`. Both need a
  run of the window to check.

## Paperless-ngx upload: token, TLS, failure paths

Reviewed 2026-12-18 on branch `paperless` (reqwest 0.13.5 with rustls 0.23 and ring,
rustls-platform-verifier 0.7; tested against Paperless-ngx in a throwaway container).

- **Token**: kept in the system's credential store like the PDF password (`secrets.rs`, account
  `paperless-token:<profile id>`), never in `settings.json`, the backup, the log or the
  diagnostics. The window sends a new token only with `profile_save`; no command returns it
  (`profile_has_token` answers yes or no; "Test connection" uses the typed token or the stored
  one inside the core). It is removed when its profile is deleted or set back to the folder
  only. Once used, it and Paperless-ngx's host are registered with the log's redactor, so even a
  stray log line would blank them; error texts never contain the address (reqwest's URL is
  stripped) or the token, and the header is marked sensitive. `tests/paperless.rs` checks the
  settings file, the log and the diagnostics after uploads, failures and a deliberately logged
  token.
- **TLS**: HTTPS unless the user types `http://` (the editor then warns that the token travels
  unencrypted). Certificates are checked by the operating system's verifier (Windows certificate
  store, the distribution's on Linux), so a private CA works once installed there; there is no
  "accept anyway". Self-signed, expired and wrong-host certificates fail with a plain message
  (ignored test `untrusted_certificates_are_errors`, run against badssl.com). An `https://`
  address never falls back to `http://`.
- **Connection check**: `GET /api/ui_settings/` with the token (it needs only a valid token and
  names the token's user; `GET /api/` merely redirects to the schema view in Paperless-ngx 3,
  without looking at the token).
- **No surprises on the way**: no proxy (neither the system's nor `HTTP(S)_PROXY`), no
  redirects (a token must not follow one to another host; a redirect is shown as an error that
  asks to check the address), connect timeout 10 s, 20 s for the check and lookups, 5 min for an
  upload. Answers are read as JSON only; anything else is "not Paperless-ngx".
- **Never losing a scan**: the PDF is built first. "Paperless" uploads it and writes it into the
  profile's folder only when the upload fails; "Both" writes the folder copy first. When the
  folder fails too, the PDF is kept to be sent again (see below). A Paperless-ngx task id shows
  only that the upload was accepted; consumption can still fail on the server (then it shows in
  Paperless-ngx's own task list).
- **Names**: correspondent, document type and tags are looked up by name (`name__iexact`) and sent
  as ids; unknown names are left out and listed, nothing is created on the server. The title is
  the file name; the multipart field values come from the profile and the sanitised file name,
  quotes and line breaks are removed from the file name parameter.
- Paperless-ngx cannot read encrypted PDFs, so a profile with a PDF password cannot send to it
  (refused when saving the profile).
- Residual: the token has the rights of its Paperless-ngx user; a dedicated user that may only
  add documents limits what a leaked token can do (worth a line in the guide later). Plain
  `http://` exposes the token to anyone on the path; it is the user's explicit choice.

## Documents kept to be sent again

- **Where**: `outbox` in the app folder (on Linux and macOS readable by its owner only), the finished
  file with a note: place, profile id, names, tags, the reason. No password and no token; they are read
  from the credential store for each try. Not in a backup; the log and the diagnostics only count them.
- **Which server**: the profile's address together with the profile's secret of that moment, so a token
  never goes to a server it was not typed for.
- **Web interface**: a waiting file can be downloaded, tried and discarded only when signed in; the
  browser names an entry, never a path.
- Residual: a document that waits for years stays there for years, until it arrives or is discarded.

## WebDAV upload

Reviewed 2026-12-23 on branch `webdav` (tested against Nextcloud 35.0.4 in a throwaway container).

- **Connection**: the client of the Paperless-ngx upload, with the same rules (HTTPS unless
  `http://` is typed, the system's certificate check, no proxy, no redirects, timeouts).
- **Password**: in the system's credential store (`webdav-password:<profile id>`), never in
  `settings.json`, a backup, the log or the diagnostics; no command returns it. It goes when the
  profile no longer uploads there. User, password, folder and host are registered with the log's
  redactor.
- **Nothing is replaced**: a taken name is found out first (`PROPFIND`), and the upload says
  `If-None-Match: *` as well. A server that ignores that header could still replace a file made in
  the moment between the two.
- **Staying below the address**: the folder's parts and the file name are added as single,
  percent-encoded path segments; `.` and `..` are refused.
- **Never losing a scan**: when uploading fails and no folder is a target, the file goes into the
  main folder; when that fails too, it is kept to be sent again (see above). After a timeout the server may
  hold an incomplete file next to the complete one here.
- Residual: the password has the rights of its user; an app password can be withdrawn on its own.

## S3 upload

Own check while building it, 2026-12-25 (tested against Garage 2.1.0 in a throwaway container).

- **Connection**: the same client and rules as for WebDAV and Paperless-ngx (HTTPS unless `http://`
  is typed, no proxy, no redirects, timeouts).
- **Secret key**: in the system's credential store (`s3-secret:<profile id>`), never in
  `settings.json`, a backup, the log or the diagnostics; no command returns it. It is never sent:
  requests carry a signature made with it (AWS Signature Version 4, checked against the examples in
  Amazon's documentation). The access key id is no secret and is in the settings. Keys, bucket,
  folder and host are registered with the log's redactor.
- **Nothing is replaced**: the name is looked up first (`HEAD`), and the upload says
  `If-None-Match: *`. When the key may not look files up, nothing is uploaded. A service that
  refuses the condition (501) gets the file without it. There, and where the condition is ignored, a
  file made in the moment between the two could be replaced.
- **The content is signed** (SHA-256), also over plain HTTP, where the scan itself can be read by
  others on the network; the window says so.
- **Never losing a scan**: as with WebDAV, the main folder takes the file when uploading fails.
- Residual: the key has the rights it was given; one that is limited to a single bucket is best.

## PaddleOCR models

Own check while building it, 2026-12-23.

- **Only on a click**: the desktop app fetches two fixed files from modelscope.cn, nothing about
  the user or the scans is sent (the request says `Lectoscan` without a version). The pages are
  read on the computer.
- **Only the known files**: HTTPS only, also after a redirect; size and SHA-256 are in the program.
  A file is written as `.part` and takes its name only when both match.
- Residual: later starts check the size only. Whoever can write into the app's folder could swap a
  model, but could change the settings as well.

## Network: data from the network and capture files

Review of everything Lectoscan reads from the local network (a malicious device can answer instead
of the scanner) and of the command-line tool's capture reader (pcap files from anywhere).
December 2026, branch `secnet`. The updater, PDF encryption, the password store and save paths
were reviewed separately.

### Scope

- `crates/lectoscan-proto`: frames, SCSI replies and sense data, INQUIRY, status (C2), reply
  codes, the user and profile list (JSON), discovery replies, the JPEG header patch.
- `crates/lectoscan-net`: transport, session (scan loop), search, pairing, button wait.
- The path of a received JPEG into `lectoscan-doc` (decode, size limits).
- `lectoscan capture analyse` and `capture redact` (`tools/lectoscan-cli/src/capture`).

### Findings and fixes

| Severity | Finding | Fix |
|---|---|---|
| Medium | A device could send a page side of up to 256 chunks of 64 MiB (16 GiB) per side. | At most 128 MiB per side (`MAX_PAGE_BYTES`); the scan stops with an error, earlier sheets are kept. |
| Medium | A device that never reports an empty feeder made the scan loop run forever, every sheet kept in memory (a scan cannot be cancelled). | At most 1000 sheets per scan (`MAX_SHEETS`; the feeder holds 50). |
| Low | A search kept every different discovery reply: a flood of datagrams grew the list without bound (and the duplicate check quadratically). | At most 256 replies per search (`MAX_REPLIES`). |
| Low | Model names from discovery replies were taken as they came (lossy UTF-8): escape sequences and line breaks reached the terminal (`lectoscan find`) and the window. | Only printable ASCII, everything else `?`. User and profile names printed by `lectoscan list` lose control and direction characters. |
| Low | Found by fuzzing: a long number in another user's entry of the scanner's list (e.g. `5.5e49` with many digits) was written back slightly changed (`serde_json` parsed it to the nearest but one float). Lectoscan promises to leave other entries unchanged. | `serde_json` with `float_roundtrip`: numbers are written back as read. |
| Low | `capture analyse/redact`: a pcapng simple packet block of 12 bytes panicked (slice out of range). | Skipped as metadata. |
| Low | `capture analyse/redact`: TCP sequence numbers far apart were filled with zeros, up to 2 GiB per gap and direction. | Gaps are filled only up to four times the data seen; the stream ends at a larger gap. |
| Low | `capture redact` panicked on payload placed past a stream's end (reachable with the gap limit). | Such payload is blanked. |
| Info | `json_reply`: `36 + length` could overflow on 32-bit targets. | Saturating addition. |

Every fix has a regression test (`lectoscan-proto`, `lectoscan-net` session/find tests, CLI capture
tests).

### Judged safe, and why

- **Frames**: the length field is checked (16 bytes to 64 MiB) before anything is buffered; every
  connect, send and receive has a time limit (300 ms to 20 s), so a device that trickles bytes or
  never stops sending is cut off; a reply too short or with a bad magic ends the channel.
- **SCSI replies, sense, status, image info, INQUIRY**: all reads go through length checks or
  `get()`; the READ chunk counter is a checked `u8`; INQUIRY text is reduced to printable ASCII.
- **User list JSON**: bounded by the frame limit; `serde_json` stops at nesting depth 128. Before
  anything is written the new list is compared entry by entry with the old one (other users and
  profiles unchanged and in place); a foreign identity or a list without selection is refused.
  JSON sent to the scanner is built with `serde_json` escaping.
- **JPEG**: the height patch only lowers the header height and changes two bytes; decoding uses
  the `image` crate's default limit (512 MiB per image), so a header claiming 60000 x 60000 px is
  refused before allocating (test in `lectoscan-doc`). A width and height from the image info are
  used for the PDF only when the JPEG cannot be decoded; wrong values give a distorted page, nothing
  more.
- **Names and paths**: nothing the device sends reaches a file name (names come from the
  settings, date and profile). Log lines are flattened to one line and redacted; the window shows
  device texts with `textContent`, never as HTML.
- **Ports**: the ports announced in a discovery reply are not used; Lectoscan connects to the
  standard ports of the answering address.
- No `unsafe` in `lectoscan-proto`, `lectoscan-net` and the capture reader.

### Fuzzing

Targets in `fuzz/` (how to run: `fuzz/README.md`), run with cargo-fuzz in a Linux container,
one process per target, `-rss_limit_mb=2048`, debug assertions on (overflow checks):

| Target | Time | Runs | Crashes |
|---|---|---|---|
| `frame` | 25 min | 13.4 million | none |
| `discovery` | 25 min | 26.0 million | none |
| `status_sense` | 15 min | 7.9 million | none |
| `jpeg_header` | 15 min | 36.6 million | none |
| `users_json` | 47 min | 4.2 million | 1 (numbers written back changed, see above; fixed, then 25 min clean) |
| `jpeg_decode` | 50 min (25 min with inputs up to 4 KB) | 0.22 million | none; peak memory 687 MB |
| `pcap` | 105 CPU minutes (30 min, then 3 processes for 25 min) | 1.37 million | none (the two capture bugs above were found by review and tests first) |

About 4.7 CPU hours in all (December 2026, nightly 1.102). No target exceeded 700 MB.

Added in version 0.1.2, run the same way (11 minutes each, one process per target, inputs up to
4 KB):

| Target | Time | Runs | Crashes |
|---|---|---|---|
| `mqtt_packet` | 11 min | 3.6 million | none; peak memory 625 MB (a packet's length is checked before its 1 MiB buffer is taken) |
| `escl_settings` | 11 min | 15.7 million | none |
| `api_request` | 11 min | 24.8 million | none |

### Residual risks

- **No authentication in the protocol.** Any device on the network can answer a search or take over
  the remembered address. It then receives what a registration carries (host ID, user and profile
  ID, the network card's MAC, the PC's address and time zone), enough to register as Lectoscan at the
  real scanner, which anyone on the network can do anyway. It can deliver pages of its choosing
  into a scan (they are saved and read by the text recognition) and refuse or answer pairing. It
  cannot choose file names or folders, run code or, after the fixes above, exhaust the memory.
  Its address is remembered until a connection to it fails. Lectoscan has no way to tell the real
  scanner from a copy (the INQUIRY data and serial number can be copied too): use it in a network
  you trust (see `SECURITY.md`).
- **Memory while preparing pages**: up to 8 pages are prepared side by side (2 at 600 dpi), each
  allowed up to 512 MiB decoded plus working copies; a malicious device could make one scan take
  several GB for a moment.
- **Pairing backup**: the list read before pairing is stored as a backup file as it came (up to
  the 64 MiB frame limit).

## AirScan (eSCL) server in the service

`lectoscan-service` offers the scanner as an eSCL scanner (`crates/lectoscan-escl`): an HTTP server
(hyper 1, HTTP/1.1, no TLS) and a multicast DNS responder (`mdns-sd`). December 2026, branch `escl`.

The desktop app offers the same (`apps/lectoscan/src-tauri/src/airscan.rs`), off until switched on in
the settings, where the card says that there is no password. It always refuses sources outside the
local network (no counterpart of `--escl-any-source`). It never touches firewall rules. The name it
announces contains the computer's name; the log does not. A restored backup brings the switch along.

### By design

- **No authentication**: eSCL v1 has none, and the clients (macOS, SANE `airscan`, Windows, Mopria)
  offer none. Anyone on the local network can start a scan (it needs paper in the feeder), read the
  status with the job addresses, and fetch a scan that runs, also one somebody else started (as with
  any network scanner). The guide says so; `--escl off` switches the server off.
- **What is reachable**: capabilities, status, the icon, and the documents of the jobs, built in
  memory from the pages just scanned. No saved files, no settings, no log, no file paths: nothing
  of the request reaches a path, and the pages of a job are dropped once fetched, cancelled, or after
  5 minutes unfetched.

### Measures

- **Local network only**: connections from addresses outside the private ranges (RFC 1918, link-local,
  IPv6 unique local, loopback) and outside the networks of the machine's own interfaces are closed
  without an answer (`--escl-any-source` lets them in, e.g. over a VPN). The address is not logged.
  `--escl-bind` limits listening and the announcement to one address.
- **Web pages**: a request with an `Origin` header (every cross-site POST of a browser and every
  request of a page's script) is refused with 403, and so is a `Host` that is a DNS name outside the
  local network (DNS rebinding: a public name pointed at the local address). Accepted are addresses,
  single-label names and the usual local endings (`.local`, `.lan`, `.home.arpa`, `.fritz.box` …);
  a client set up by hand with another DNS name gets 403 and has to use the address.
- **Limits**: request header and body within 10 s each, scan settings at most 64 KiB (413 above),
  at most 32 connections at a time, DTDs refused when reading the settings (roxmltree, no external
  entities). One job at a time; a job while any scan runs, or while the scanner is held by another
  program or computer, gets 503. A client that never fetches holds the pages of one scan for at most
  5 minutes.
- **No fight for the scanner**: jobs use the core's scan lock, so the Scan button, the app's own
  scans and eSCL never run at once; the button waits while an eSCL job scans.
- No `unsafe`. Tests: `crates/lectoscan-escl/tests/escl.rs` (job life cycle, busy, cancel, Origin,
  Host), `src/server.rs` (source addresses, Host names).

### Residual risks

- Plain HTTP: anyone who can read the local network's traffic sees the scans. eSCL over TLS
  (`_uscans._tcp`) needs a certificate the clients trust; not offered.
- A device on the local network can scan whatever is left in the feeder, and keep the scanner busy
  with jobs one after the other (each needs paper).
- The multicast DNS responder answers on every network adapter (or the one of `--escl-bind`); its
  announcement names the port, the UUID of the installation (`escl.json`) and the name set.

## Web interface of the service

`tools/lectoscan-service/src/web`: an HTTP server of its own (hyper 1, no TLS) on port 8766, on in the
Docker image, otherwise off. December 2026.

- **Who gets in**: only local network addresses, and only with the password. It is chosen once with
  a random code the service prints to its output (not into the log file). `web.json` (mode 600) keeps
  a salted PBKDF2-SHA256 hash with 600,000 rounds. An unreadable `web.json` stops the page instead of
  offering the first opening again.
- **Guessing**: five wrong tries and the address waits a minute (IPv6: the whole /64); one password
  is checked at a time.
- **Sessions**: a random 256-bit token in a cookie (`HttpOnly`, `SameSite=Strict`), kept in memory
  only, so a restart signs everybody out, as does a new password.
- **Other web sites**: a request that changes something must have this page's `Origin` (or
  `Sec-Fetch-Site: same-origin`). The page allows only its own scripts and styles (CSP), cannot be
  framed, and puts names from outside only into `textContent`.
- **Files**: documents are addressed by their number in the list of recent scans, never by a path.
  Profile folders are checked part by part and stay below the scans folder.
- **Pages before saving**: addressed by their number, and only those of the waiting scan.
- **Secrets of destinations**: the page can set them, never read them. They go to `secrets.json` (mode
  600). A stored Paperless-ngx token or WebDAV password is not used for another server address, so
  whoever is signed in cannot send it to a server of their own. (S3 secrets only sign requests and are
  never sent.) Signed in, one can make the service connect to any address typed as a destination.
- **Left**: the password and the scans cross the local network unencrypted; cookies are shared by
  all ports of a machine, so another web service on the same address could read the session.
- No `unsafe`. Tests: `tools/lectoscan-service/tests/web.rs` and in the modules.

## Local API and MQTT (scripts and Home Assistant)

`crates/lectoscan-automation`: a local HTTP API (hyper 1, HTTP/1.1, no TLS) and an MQTT 3.1.1 client
of our own (`src/mqtt/client.rs`; TLS with rustls and ring through tokio-rustls, certificates
checked against the system's store by `rustls-platform-verifier`) with Home Assistant discovery. In
the service and in the desktop app, both off by default. December 2026, branch `homeauto`.

`POST /api/v1/ocr` reads PDF files from outside (`crates/lectoscan-doc/src/pdf_file.rs`, `pdf_ocr.rs`):
our own small reader without `unsafe`, with limits on size, nesting, unpacked data, pages and picture
size, and one on the work for the whole file (a small file can ask for the same picture a thousand
times), tested with thousands of damaged files. It needs the token, takes one file at a time (three wait), stops when the client
hangs up and keeps
nothing on the disk.

The MQTT client is our own because the pure-Rust client crates (`rumqttc` 0.25) bring
`rustls-webpki` 0.102 with five open advisories (RUSTSEC-2026-0049, -0098, -0099, -0104, -0382),
even when TLS is set up from outside. It speaks only what Lectoscan needs: CONNECT with clean
session, last will and login, PUBLISH (QoS 1, acknowledgements not waited for; the state is
published anew at every connect), SUBSCRIBE (QoS 1), PUBACK for incoming QoS 1, PINGREQ and
DISCONNECT. Incoming packets larger than 1 MiB end the connection; lengths are checked before
anything is read into memory.

### By design

- **What goes out**: the connection state, scanning, paper in the feeder, the active profile's
  name, and per saved document its file name (or Paperless-ngx title), page count, time and
  profile. The API (local, with the token) also gives the file paths and Paperless-ngx task ids;
  MQTT never gives a path. Never the text of a document, never a file's content, never the
  scanner's serial number or address (topics use the first eight hex digits of the installation's
  UUID).
- **Who can scan**: whoever has the API token, and whoever may publish to the MQTT broker (the
  profile buttons). A scan saves where the profile says, as the Scan button would; it cannot pick
  a folder, a name or anything outside the profiles.

### Measures

- **Token**: 32 bytes from the system's random source (`getrandom`), 64 hex digits. The desktop
  app keeps it in the credential store (`api-token:automation`) and shows it once, when it is made;
  *New token* replaces it at once. The service takes `LECTOSCAN_API_TOKEN` or `api_token` from
  `secrets.json` and writes a new one there at its first start (through a temporary file with mode
  600; the file is refused when others may read it). Compared in constant time for equal lengths
  (every byte looked at); kept out of the log (redacted like an id).
- **Every request needs the token**, unknown paths included (401 with `WWW-Authenticate: Bearer`);
  refused requests are logged at most once a minute, without the address.
- **No browsers**: a request with an `Origin` header (any cross-site request of a page's script,
  any cross-site POST) gets 403 before the token is looked at, and no CORS headers are sent, so a
  web site cannot use the API even on 127.0.0.1. A page that points its own DNS name at 127.0.0.1
  (DNS rebinding; its GET requests are same-origin and carry no `Origin`) still lacks the token:
  the browser never adds an `Authorization: Bearer` header by itself.
- **Listening**: 127.0.0.1 in the desktop app, always. The service listens on 127.0.0.1 unless
  `LECTOSCAN_API_BIND` says otherwise (the guide warns that the token then crosses the network in
  plain HTTP).
- **Limits**: request header and body within 10 s each, scan request at most 4 KiB (413 above),
  unknown fields refused (a typo is no scan with the active profile), at most 16 connections at a
  time (event streams included; they get a comment line every 20 s and end when the client goes).
  One scan at a time through the core's scan lock: a second gets 409. A scan runs in its own task,
  so a client that hangs up does not cut the scan or its saving short.
- **MQTT**: the password comes from the credential store or `secrets.json`/the environment and is
  kept out of the log; the broker address must not carry credentials. Commands are only taken from
  `lectoscan/<id>/scan/<profile>`, only as `PRESS` and only when not retained (a retained message
  would scan at every connect; the empty message that clears one does not scan either). A last will makes the broker set `offline`; discovery of deleted profiles' buttons is
  removed (also stale ones left at the broker from an earlier run).
- No `unsafe`. Tests: `crates/lectoscan-automation/tests/api.rs` (token, Origin, status, scan,
  events, refusals), `tests/mqtt_payloads.rs` (snapshots of every message), `src/mqtt/client.rs`
  (packet encoding, lengths, size limit), `tests/mqtt_broker.rs` (a real Mosquitto: discovery,
  button scan, retained command ignored, button removal, clean stop, last will),
  `tools/lectoscan-service/tests/service.rs` (the command line against the API); by hand the
  service against Mosquitto with `mosquitto_sub`/`mosquitto_pub` and `kill -9` (last will).

### Residual risks

- Plain HTTP: on 127.0.0.1 only processes of this machine see the traffic; with another bind
  address anyone on the path reads the token. No TLS offered for the API.
- Any program running as the user can read the token where it is kept (credential store,
  `secrets.json`), as it can read the scans themselves.
- MQTT without TLS (`mqtt://`) shows the password and the messages to the network; a broker without
  access control lets anyone press the scan buttons (scans need paper in the feeder and only save
  where the profiles say).
