# Rules for AI agents

For AI coding agents (Claude Code, Codex, Copilot agents and others) working in this repository.
Humans: see [CONTRIBUTING.md](CONTRIBUTING.md) and [AI_POLICY.md](AI_POLICY.md).

## Checks before every commit

- Write the test first, watch it fail, then make it pass.
- `cargo fmt --check`
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- `cargo test --workspace --all-features`
- Python tools: `python -m unittest discover -s tools/<folder>`

Don't claim something works without having run it. UI changes: drive the window with the
built-in test scanner (see `tools/app-test/README.md`) and look at the screenshots.

## No private data

- Never commit or paste real scans, identity files (`identity.json`), MAC or IP addresses, serial
  numbers, user or profile IDs, or packet captures.
- `captures/` stays outside git (it is ignored); nothing from it goes into code, tests, docs or
  commit messages. Test fixtures use made-up content and the documentation addresses
  `192.0.2.0/24`.
- Test with the built-in test scanner (cargo feature `fake`, `ONYXSCAN_FAKE=1`) and a temporary
  app folder (`APPDATA` / `XDG_CONFIG_HOME`).

## Style

- User interface texts: German and English, short, no emojis. Every text the user sees lives in
  the language files `crates/onyxscan-app/locales/de.json` and `en.json` (same keys in both; a
  test checks it): Rust uses `onyxscan_app::i18n::{t, tf}`, the windows `T(key)` and
  `data-i18n` attributes. No user texts as literals in Rust, JS or HTML.
- Code comments, doc comments, commit messages: English. No emojis anywhere.
- Look: the AMOLED design in `docs/design/` — true black background, one blue accent
  (`#2f6bff`), white primary buttons, rounded corners. Don't introduce other themes.
- Rust: edition 2024, no `unsafe` without a `SAFETY:` comment, errors as plain messages for the
  user from the language files. The library crates (`onyxscan-proto`, `-net`, `-doc`) and the
  command-line tool speak plain English; `onyxscan_app::messages` turns their errors into the
  user's language.

## Layout

- `crates/onyxscan-proto` — bytes on the wire (frames, SCSI commands, status, JSON lists)
- `crates/onyxscan-net` — network sessions, pairing, discovery, the fake scanner
- `crates/onyxscan-doc` — cropping, orientation, OCR, blank pages, grey, PDF writer
- `crates/onyxscan-app` — app logic without a window (settings, scanning, saving, backups)
- `apps/onyxscan` — the Tauri app (`src-tauri`, `ui`)
- `tools/` — command-line tool, capture and analysis tools, app test drivers
- Protocol knowledge: `docs/protocol/ix1600-notes.md`
