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
  never calls anything else. A test build's `ONYXSCAN_UPDATE_URL` exists only with the `fake`
  feature (never in releases); plain http needs a debug build or a `--config` override.
- The endpoint is https only (the plugin rejects other endpoints when reading the config; a test
  asserts the endpoint, the key, and that no `dangerous…` option or `allowDowngrades` is set).
- A forged `latest.json`: another download URL fails the signature; an older or equal version is
  never offered (`version > current`); a missing or broken signature is a parse or signature
  error; an old signature paired with a new version number fails the signed version (above). The
  release notes from it are shown with `textContent`, never as HTML.
- The quiet NSIS install: the installer is written to a new random folder in the user's `%TEMP%`
  only after verification and started with arguments from the config and the app's own command
  line (`/S /UPDATE …`); nothing from `latest.json` reaches the command line. Onyxscan installs
  per user, so the short window between writing and starting the file is no privilege boundary.
- The backup before an update (`update_backup.rs`) copies `settings.json`, `identity.json` and
  `scanner.json` into `%APPDATA%\Onyxscan\backups\vor-update-<time>-<version>`; the version is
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
  Service), service `Onyxscan`, account `pdf-password:<profile id>`. The window sends a new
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
