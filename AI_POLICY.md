# AI policy

Onyxscan was built with the help of AI (Anthropic's Claude) and every change was reviewed and
tested, the scanner parts on a real ScanSnap iX1600. Contributions made with AI tools are welcome
under the same idea: a human understands, tests and stands behind every change.

## Contributions with AI help

- **Allowed, with disclosure.** If an AI tool helped write code, tests, documentation or a
  translation, say so in the pull request: which tool and what it was used for (e.g. "Claude
  wrote the first version of the parser, I reviewed and tested it").
- **A human is responsible for everything submitted.** Whoever opens the pull request has read
  and understood every line, has run the checks (`cargo fmt --check`, `cargo clippy --workspace
  --all-targets --all-features -- -D warnings`, `cargo test --workspace --all-features`) and can
  answer questions about the change without asking the AI again.
- **Especially welcome with AI help:**
  - translations of the user interface — reviewed by someone who speaks the language;
  - documentation and additional tests;
  - analysing captures of other scanner models — only with a real capture as evidence, and with
    all private data removed (see below).

## Private data

Never put private data into issues, pull requests, tests or an AI tool: no real scans, no
identity files (`identity.json`), no MAC or IP addresses, no serial numbers, no packet captures
that still contain them. Redact first, or use the built-in test scanner (cargo feature `fake`)
and made-up test pages.

## The app itself

Onyxscan never sends scans or document text to AI or cloud services. Text recognition runs
locally (Windows' built-in OCR, Tesseract on Linux). There is no telemetry.

## Security

Report security problems privately (see [SECURITY.md](SECURITY.md)), never in a public issue.
Findings from automated or AI scanners must be checked by a human before they are reported.

## When the rules are not followed

- Missing disclosure or a change that looks unreviewed: we ask first.
- Repeatedly submitting unreviewed AI output leads to a block from the repository.

## Maintainers

The same rules apply to the maintainers: AI-made changes are reviewed and run through all checks,
and scanner-related changes are tested on a real device before a release.

## AI agents

Rules for AI agents working in this repository: [AGENTS.md](AGENTS.md).
