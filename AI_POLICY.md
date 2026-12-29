# AI policy

Most of Lectoscan's code is written by AI (Anthropic's Claude). The maintainer decides what gets
built, tries it on a ScanSnap iX1600 and does not read every line. Automated tests check each
change. Models marked as untested have not been tried on a real scanner.

So nobody here expects you to understand every line either. AI help is welcome.

## If you send something

- Say that an AI tool helped. One sentence is enough: "Claude wrote the fix, I tried it on my
  iX1500".
- Use your own words for that. Please leave out the lines tools add by themselves, such as
  "Generated with Claude Code", in messages, pull requests and commits.
- Try it if you can. If you can't, say so, that's fine too.
- Don't send piles of generated pull requests that nobody has tried. Those get closed.

## Private data

Never put private data into issues, pull requests, tests or an AI tool: no real scans, no
identity files (`identity.json`), no MAC or IP addresses, no serial numbers, no packet captures
that still contain them. Redact first, or use the built-in test scanner (cargo feature `fake`)
and made-up test pages.

## Security

Report security problems privately (see [SECURITY.md](SECURITY.md)), never in a public issue. If a
tool found it, say so and describe how to reproduce it.

## The app itself

Lectoscan never sends scans or document text to AI services. Text recognition runs on your own
computer. There is no telemetry.

## AI agents

Rules for AI agents working in this repository: [AGENTS.md](AGENTS.md).
