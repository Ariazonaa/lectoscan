# Security

Please report security problems privately, not in a public issue: use GitHub's
"Report a vulnerability" (private vulnerability reporting) on this repository, or e-mail
**gh-contact@ariazonaa.net**.

Include what you found, how to reproduce it and which version you used. Leave out private data
(scans, identity files, addresses). Findings from automated or AI scanners: please check them
yourself before reporting.

Lectoscan talks to the scanner over the local network without encryption, because the scanner's
protocol has none; use it in a network you trust.

What a device on the network can and cannot make Lectoscan do, and how the code that reads its
data was reviewed and fuzzed: [docs/security-review.md](docs/security-review.md).
