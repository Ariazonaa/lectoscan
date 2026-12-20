# Contributors

Everyone who helped Lectoscan, with code, packet captures of their scanner, tests on real
hardware, translations, documentation or good bug reports. Add yourself in your pull request,
or ask us to add you.

## Maintainer

- [Ariazonaa](https://github.com/Ariazonaa)

## Contributors

- *(your name here)*

## Thanks

Public research that made the protocol work easier:

- [scansnack](https://github.com/elte0/scansnack) (MIT, Copyright (c) 2026 elte0), the
  iX1500/iX500 Wi-Fi write-up that started the protocol work; the iX1500 support takes its
  documented bytes and sequences (byte templates and sequences from its code, credited in
  `THIRD_PARTY_NOTICES.md`)
- [snapctl](https://github.com/thecodinglab/snapctl) (MIT, Copyright (c) 2026 Florian Walter), the
  iX2500 Wi-Fi protocol description (`docs/protocol.md`) the iX2500 support is built from; the scan
  task, the profile archive and the pinned TLS verifier are adapted from its code (credited in
  `THIRD_PARTY_NOTICES.md`)
- [ix1300-wifi](https://github.com/zer0pwned/ix1300-wifi) (MIT, Copyright (c) 2026 zer0pwned), the
  iX1300 Wi-Fi protocol description (`PROTOCOL.md`, tested on the device) the iX1300 support is
  built from; its `E9`/`D4` blocks and scan loop are followed (credited in `THIRD_PARTY_NOTICES.md`)
- [scansnap-vens](https://github.com/P4suta/scansnap-vens) (MIT OR Apache-2.0, Copyright (c)
  Yasunobu), the iX1300 eSCL bridge whose decision to reuse the host ID registered on the scanner
  and whose rules for keep-alive, trigger repeats and READ replies the iX1300 support follows
  (credited in `THIRD_PARTY_NOTICES.md`)
- [SANE `fujitsu` backend](https://gitlab.com/sane-project/backends), USB command facts (facts
  only)
- [panelbeater](https://github.com/appositeit/panelbeater) (GPL-2.0), iX1500/iX1600 user reports
  read for facts only; no code copied
