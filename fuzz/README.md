# Fuzz targets

[cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) targets for everything Lectoscan reads from
the network or from capture files. The directory is its own Cargo workspace, so the normal build
and `cargo test --workspace` never compile it. It needs a nightly toolchain and Linux or macOS
(libFuzzer); on Windows run it in a container or WSL.

| Target | What it feeds |
|---|---|
| `frame` | ssNR frame splitting (`frame_spans`) and reassembly (`FrameReader`), any cut |
| `status_sense` | SCSI replies, sense data, INQUIRY, status (C2), reply error codes, JSON part of 0x41 replies |
| `users_json` | user and profile list (0x0100), selected profile (0x0200), building the list to write; checks that other users stay unchanged |
| `discovery` | discovery replies of all dialects, merging per address; checks that names stay printable |
| `jpeg_header` | JPEG size and the 600 dpi height patch; checks that only the two height bytes change |
| `jpeg_decode` | decoding a received page as the app does (memory limit of the `image` crate) |
| `pcap` | `capture analyse` and `capture redact` on pcap and pcapng files; checks that the rewritten and the redacted copy read back |
| `mqtt_packet` | MQTT packets from a broker read off the stream (remaining length, size limit) and PUBLISH bodies; checks that a message read is written the same way again and that the packets Lectoscan builds read back |
| `escl_settings` | `ScanSettings` an eSCL client posts; checks that the resolution is one offered |
| `api_request` | the local API's `Authorization: Bearer` token and the JSON body of `POST /api/v1/scan`; checks that the token is a trimmed piece of the header and compared exactly, and that a profile name read is read the same again |

## Run

```sh
rustup toolchain install nightly --profile minimal
cargo install cargo-fuzz
cd fuzz
cargo +nightly fuzz run frame corpus/frame seeds/frame -- -max_total_time=600 -rss_limit_mb=2048
cargo +nightly fuzz run jpeg_decode corpus/jpeg_decode ../crates/lectoscan-doc/tests/fixtures -- -rss_limit_mb=2048
```

New inputs go to the first directory (`corpus/<target>`, not in git); `seeds/<target>` holds
small made-up inputs to start from (documentation addresses, invented IDs). A crash is saved under
`artifacts/<target>/`; `cargo +nightly fuzz run <target> <file>` replays it. Fix it with a
regression test in the crate it belongs to, never by committing the crash file if it might hold
real data.

The `pcap` target compiles the command-line tool's capture modules in from their source files
(`src/lib.rs`), since the tool is a binary crate.

Results of the last run: `docs/security-review.md`.
