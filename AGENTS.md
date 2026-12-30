# Rules for AI agents

For AI coding agents (Claude Code, Codex, Copilot agents and others) working in this repository.
Humans: see [CONTRIBUTING.md](CONTRIBUTING.md) and [AI_POLICY.md](AI_POLICY.md).

## Checks before every commit

- Write the test first, watch it fail, then make it pass.
- `cargo fmt --check`
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- `cargo test --workspace --all-features`

Don't claim something works without having run it. UI changes: drive the window with the
built-in test scanner (see `tools/app-test/README.md`) and look at the screenshots.

## No private data

- Never commit or paste real scans, identity files (`identity.json`), MAC or IP addresses, serial
  numbers, user or profile IDs, or packet captures.
- `captures/` stays outside git (it is ignored); nothing from it goes into code, tests, docs or
  commit messages. Test fixtures use made-up content and the documentation addresses
  `192.0.2.0/24`.
- Test with the built-in test scanner (cargo feature `fake`, `LECTOSCAN_FAKE=1`) and a temporary
  app folder (`APPDATA` / `XDG_CONFIG_HOME`).

## Style

- User interface texts: German, English, French, Spanish and Italian, short, no emojis. Every text the user sees lives in
  the language files `crates/lectoscan-app/locales/{de,en,fr,es,it}.json` (same keys in all; a
  test checks it): Rust uses `lectoscan_app::i18n::{t, tf}`, the windows `T(key)` and
  `data-i18n` attributes. No user texts as literals in Rust, JS or HTML.
- Code comments, doc comments, commit messages: English. No emojis anywhere.
- No "Generated with ..." line in issues, pull requests or commit messages. Say in one plain sentence
  that AI helped (see [AI_POLICY.md](AI_POLICY.md)).
- Look: floating rounded panels (sidebar, page with its tools and dock, file panel), icon tools
  with a tooltip and `aria-label`, settings in tabs. A new installation looks as the system (Light or
  Black). Black, the first theme, has a true black background, one blue accent (`#2f6bff`) and white primary buttons; Light, Dark grey, Warm light
  and High contrast (nothing translucent) share its shapes and the one blue, Glass is translucent
  with crimson. New colours only as variables, in every theme's block at the top of
  `apps/lectoscan/ui/app.css`, which also says how to add a theme (a test checks the blocks and
  their contrast).
- Rust: edition 2024, no `unsafe` without a `SAFETY:` comment, errors as plain messages for the
  user from the language files. The library crates (`lectoscan-proto`, `-net`, `-doc`) and the
  command-line tool speak plain English; `lectoscan_app::messages` turns their errors into the
  user's language.

## Layout

- `crates/lectoscan-proto`: bytes on the wire (frames, SCSI commands, status, JSON lists)
- `crates/lectoscan-net`: network sessions, pairing, discovery, the fake scanner
- `crates/lectoscan-doc`: cropping, orientation, OCR, blank pages, grey, PDF writer
- `crates/lectoscan-app`: app logic without a window (settings, scanning, saving, backups)
- `apps/lectoscan`: the Tauri app (`src-tauri`, `ui`)
- `tools/`: command-line tool, capture and analysis tools, app test drivers
- Protocol knowledge: `docs/protocol/ix1600-notes.md`
