# Contributing to Lectoscan

Thanks for wanting to help. Lectoscan is a hobby project: answers can take a while, and there is
no guarantee that every idea gets built. Good, small, tested changes have the best chance.

Issues and pull requests can be written in **English or German**; we answer in the language you
used.

## Ways to help

- **Report a bug**: open an issue with what you did, what you expected, what happened, your
  scanner model and firmware, Lectoscan version and operating system. Attach the diagnostics file
  (Settings, "Save diagnostics"): it holds these and the app's log, without private data.
- **Test with your scanner**: especially models other than the iX1600 (see below).
- **Translate** the user interface, one language file per language, sent as a pull request.
- **Code, tests, documentation**: look for issues labelled `good first issue` if you are new.

## Before you start

- **Larger changes** (new features, refactors, new scanner backends): open an issue first, so we
  can agree on the approach and nobody works for nothing.
- **Small fixes** (typos, obvious bugs, a missing test): send a pull request directly.
- **Draft pull requests are welcome**: open one early if you want feedback.

## Development

```
cargo build
cargo test --workspace --all-features
```

The app: `cd apps/lectoscan && npm install && npx tauri dev` (Windows needs WebView2; Linux needs
WebKitGTK, see `packaging/linux/Dockerfile` for the package list). No scanner at hand? Build with
the built-in test scanner: `cargo build -p lectoscan-desktop --features fake` and start it with
`LECTOSCAN_FAKE=1`, details in `tools/app-test/README.md`.

Where things live is described in [AGENTS.md](AGENTS.md#layout); protocol knowledge is in
`docs/protocol/ix1600-notes.md`.

## Pull requests

Every pull request needs:

- **Green checks**: pull requests are only merged when all of these pass:
  - `cargo fmt --check`
  - `cargo clippy --workspace --all-targets --all-features -- -D warnings`
  - `cargo test --workspace --all-features`
- **A test** for new behaviour or a fixed bug (write it first, watch it fail).
- **Conventional commit messages**: `feat: …`, `fix: …`, `docs: …`, `test: …`, `refactor: …`,
  `build: …`, short, in English. Pull requests are squash-merged, so the PR title becomes the
  commit message.
- **Style**: user interface texts in German and English from the language files (see
  Translations), code comments in English, no emojis, the AMOLED design from `docs/design/`.
- **No private data**: no real scans, identity files (`identity.json`), MAC or IP addresses,
  serial numbers or unredacted packet captures, anywhere (code, tests, issues, screenshots).
- **AI tools** are welcome with disclosure; you stay responsible for every line. Read the
  [AI policy](AI_POLICY.md).

The maintainer reviews and merges every pull request. Changes that touch the scanner protocol
are tested on a real device before a release, by the maintainer or by an owner of that model.

## Supporting another scanner model

What helps most is a packet capture of the vendor software (ScanSnap Home) talking to your
scanner while it scans a **blank test page**, plus the firmware and ScanSnap Home versions.
`docs/scanners-scansnap-wifi.md` lists what to record for each model (start-up, a normal scan,
different settings, the scan button, paper jam, empty feeder).

Captures contain your scanner's serial number, MAC and IP addresses, your computer's and user
names and the scanned images. Two ways to share them:

- **Redacted, in the issue**: with `lectoscan capture redact`, see below.
- **Privately by e-mail** to **gh-contact@ariazonaa.net**. Captures sent this way are only used
  to add support for your model and are not published.

### A new model or a changed status

When a model is added or its status changes, update both the table under "Supported scanners" in
`README.md` and `site/models.json` (the website's list). `cargo test` fails while the two disagree
(`crates/lectoscan-app/tests/site_models.rs`).

### Recording and redacting a capture

1. **Record.** Quit ScanSnap Home, start the recording, start ScanSnap Home, scan one blank page,
   stop the recording.
   - Windows: `tools/capture/capture.ps1 -Scanner <scanner-ip> -Name <model>` in a PowerShell
     run as administrator (uses the built-in `pktmon`). The capture lands in
     `captures/<date>-<model>/scan.pcapng`; create an empty file `stop` in that folder to end it.
   - Any system: [Wireshark](https://www.wireshark.org/) on the network card the PC uses, saved as
     `.pcapng` (or `tcpdump -w scan.pcap` on macOS and Linux).
2. **Redact.** `lectoscan capture redact scan.pcapng scan-redacted.pcapng` (from a source checkout:
   `cargo run --release -p lectoscan-cli -- capture redact …`). It writes a copy in which MAC and IP
   addresses, host, user and profile IDs, user, computer and profile names, descriptions, Wi-Fi
   names, serial numbers and device names are replaced by placeholders, and every scanned image is
   blanked (the JPEG headers stay). Traffic that is not with the scanner is left out. The same
   value always gets the same placeholder, so the copy can still be analysed
   (`lectoscan capture analyse scan-redacted.pcapng` shows the same calls as for the original). If
   it reports that no scanner traffic was found, add `--scanner <scanner-ip>`.
3. **Check before posting.** Open the copy in Wireshark and search the packet bytes
   (Edit > Find Packet, "String") for your scanner's serial number (on the label underneath), your
   computer's name, your user name, your Wi-Fi name and your IP address. Nothing should be found.
   If something is, do not post the capture: send the original by e-mail instead and tell us what
   was left, so we can fix the tool.
4. **Attach** the redacted copy (`.pcapng` zipped, if GitHub refuses the file type) to the
   scanner support issue, with the model, firmware and ScanSnap Home versions.

## Translations

The user interface uses one language file per language: `crates/lectoscan-app/locales/de.json`
and `en.json`, flat objects of dotted keys (`"settings.updates.title": "Updates"`). Placeholders
in braces (`{version}`) stay as they are. A new language: copy `en.json`, translate the texts, add
the language in `crates/lectoscan-app/src/i18n.rs` and to the language choice in the settings, and
send a pull request; `cargo test` checks that every file has the same keys and placeholders.
Someone who speaks the language should have read it. AI-assisted translations are fine when
disclosed and reviewed.

## Licence

Lectoscan is licensed under MIT OR Apache-2.0. By contributing you agree that your contribution
is licensed the same way, no extra agreement needed.

Dependencies must have a licence allowed in `deny.toml` (permissive licences; no GPL, LGPL or
AGPL). When you add or update a crate (anything that changes `Cargo.lock`), regenerate
`THIRD_PARTY_NOTICES.md` and commit it with the change:

```
cargo deny check licenses bans advisories
tools/licenses/notices.sh
```

Both need the tools in the versions pinned in `.github/workflows/release.yml` (`cargo-deny`,
`cargo-about` with `--features cli`); if you would rather not install them, run the commands in a
throwaway container (for example the one from `packaging/linux/Dockerfile`). The release workflow
runs the same checks and fails if the committed file is out of date.

## Code of conduct

Be kind and constructive. This project follows the [Code of Conduct](CODE_OF_CONDUCT.md).
Contributors are listed in [CONTRIBUTORS.md](CONTRIBUTORS.md).

Security problems: [SECURITY.md](SECURITY.md), never in a public issue.
