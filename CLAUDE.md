# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

Read [AGENTS.md](AGENTS.md) first: it holds the binding rules (test first, no private data, UI texts only
from the language files, AMOLED look, English code comments). This file adds the commands and the big
picture.

## Commands

The same checks CI runs (`.github/workflows/ci.yml`, on Windows, Linux and macOS):

```
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo clippy --locked -p lectoscan-desktop --all-targets --features fake -- -D warnings
cargo clippy --locked -p lectoscan-service --all-targets --features fake -- -D warnings
cargo test --locked --workspace --no-fail-fast
for f in apps/lectoscan/ui/*.js site/*.js tools/lectoscan-service/src/web/ui/*.js; do node --check "$f"; done
```

- One test file: `cargo test -p lectoscan-app --test review`; one test: add its name,
  e.g. `cargo test -p lectoscan-proto paper_in_the_front_slot`.
- Desktop app: `cd apps/lectoscan && npm ci && npx tauri dev` (or `npx tauri build`). Rust 1.100
  (`rust-toolchain.toml`); Linux needs the WebKitGTK packages from `packaging/linux/Dockerfile`.
- Without a scanner: build with the feature `fake` and start with `LECTOSCAN_FAKE=1`;
  `LECTOSCAN_FAKE_MODEL` picks the simulated model. All variables and the window drivers
  (`cdp.mjs`, `LECTOSCAN_FAKE_CONTROL` for Windows Sandbox) are in `tools/app-test/README.md`.
- Website: `bash tools/site/assemble.sh <out>` puts `site/` together with the screenshots, media and
  logos that live elsewhere in the repo.
- `THIRD_PARTY_NOTICES.md` is generated: `bash tools/licenses/notices.sh` (cargo-about, version
  pinned in `release.yml`). Hand-written credits go into `about.hbs`, not the generated file.

## Architecture

Layers, each only using the ones above it:

1. `lectoscan-proto`: bytes only, no I/O. `model.rs` decides per scanner model which `Api` it
   speaks: `Ssnr` (iX1600/iX1500: control on TCP 53219, SCSI tunnel on 53218), `Https` (iX2500,
   JSON over HTTPS with a pinned certificate), `VensNew` (iX1300) and `VensOld` (iX500/iX100/iX110).
   Each dialect has its own module (`ix2500.rs`, `ix1300.rs`, `ix500.rs`); every protocol fact
   there names its source section.
2. `lectoscan-net`: connections. `session.rs` wraps one `Inner` per dialect behind one `Session`
   (discovery sends all probes in one round and tells the replies apart, pairing, status, scanning,
   the Scan button). `fake.rs` and `fake/*` are an in-process fake scanner per model, used by
   nearly all tests and by `--features fake` builds. Model-specific status is mapped to the
   common `Status` (e.g. `HwStatus::for_app` for the iX1300), so the app stays dialect-neutral.
   `lectoscan-usb` (ScanSnaps over USB), `lectoscan-sane` (other makers on Linux; the drivers run in
   a helper process, the program started once more, see `helper.rs`),
   `lectoscan-airscan` (network scanners of any maker, eSCL) and
   `lectoscan-device` on top: one `Link` for every scanner, whose `Abilities` say what it can do.
   Other makers' scanners implement the trait `Other`; the core asks abilities, not the kind.
3. `lectoscan-doc`: page processing (crop, orientation, blank pages, cleaning, punch holes) and
   the PDF writer (PDF/A, text layer, XMP metadata). OCR per platform in `ocr.rs`: Windows OCR via
   WinRT, Tesseract on Linux, Apple Vision on macOS.
4. `lectoscan-escl` (AirScan server) and `lectoscan-automation` (local HTTP API, MQTT with Home
   Assistant discovery).
5. `lectoscan-app`: everything without a window. `core.rs` (large) is the app state: one session,
   held pages, profiles, saving to several targets (folders, Paperless-ngx in `paperless.rs`),
   name patterns (`files.rs`), reading fields from letters (`extract.rs`). Library crates report
   plain English errors; `messages.rs` turns them into the user's language.
6. Front ends: `apps/lectoscan/src-tauri` (Tauri commands, tray/menu bar, autostart,
   `macos.rs`) with the UI in `apps/lectoscan/ui` (plain JS, no framework), `tools/lectoscan-cli`
   (`lectoscan` command, also capture analysis and redaction) and `tools/lectoscan-service`
   (headless, also the Docker image).

Texts: `crates/lectoscan-app/locales/{de,en}.json`. A key may have platform variants `<key>.mac` and
`<key>.linux` that Rust (`t`/`tf`) and the UI (`T()`) prefer on that system; the base key is the
Windows text. Say "computer", not "PC" (a test checks it).

## Tests that guard contracts

- `crates/lectoscan-app/tests/site_models.rs`: the README table under "## Supported scanners"
  (columns Model, Support, Tested on a real scanner) must match `site/models.json`, and every page
  in `site/` except `404.html` must be in `site/sitemap.xml` with its canonical address.
- `crates/lectoscan-app/tests/notices.rs`: every credit in `THIRD_PARTY_NOTICES.md` must also be in
  `about.hbs`.
- `crates/lectoscan-app/tests/i18n.rs`: same keys and placeholders in both languages, variants only
  with a base key.

## Releases

Version in the workspace `Cargo.toml` and `apps/lectoscan/package.json`. Pushing a tag `vX.Y.Z` runs
`release.yml`: it builds Windows, Linux and macOS packages, signs the updater bundles, writes
`latest.json` and creates a draft release whose notes are the `## X.Y.Z` section of `CHANGELOG.md`.
Publishing the draft triggers `docker.yml`, which builds `ghcr.io/ariazonaa/lectoscan-service`
(amd64 and arm64) from the release's service binaries. The changelog is short: one plain line per
change under New, Better and Fixed.
