# AI policy

Lectoscan was built with the help of AI (Anthropic's Claude) and every change was reviewed and
tested, the scanner parts on a real ScanSnap iX1600. Contributions made with AI tools are welcome
too: try the change and say that a tool helped.

## Contributions with AI help

- **Allowed, just say so.** If an AI tool helped, mention it in the pull request. One sentence is
  enough, e.g. "Claude wrote the fix, I tried it on my iX1500".
- **Try it before you send it.** You know what the change is for and have seen it work, or say what
  you could not test. The maintainer runs the checks before a merge.
- **Especially welcome with AI help:**
  - translations of the user interface, reviewed by someone who speaks the language;
  - documentation and additional tests;
  - analysing captures of other scanner models, only with a real capture as evidence, and with
    all private data removed (see below).

## Private data

Never put private data into issues, pull requests, tests or an AI tool: no real scans, no
identity files (`identity.json`), no MAC or IP addresses, no serial numbers, no packet captures
that still contain them. Redact first, or use the built-in test scanner (cargo feature `fake`)
and made-up test pages.

## The app itself

Lectoscan never sends scans or document text to AI or cloud services. Text recognition runs
locally (Windows' built-in OCR, Tesseract on Linux). There is no telemetry.

## Security

Report security problems privately (see [SECURITY.md](SECURITY.md)), never in a public issue.
Findings from automated or AI scanners must be checked by a human before they are reported.

## When the rules are not followed

- Something is missing or unclear: we ask.
- Only mass-produced pull requests that nobody has tried are closed, and accounts that keep sending
  them are blocked.

## Maintainers

The same rules apply to the maintainers: AI-made changes are reviewed and run through all checks,
and scanner-related changes are tested on a real device before a release.

## AI agents

Rules for AI agents working in this repository: [AGENTS.md](AGENTS.md).
