# Onyxscan: advanced use

For scripts, servers and going back. The everyday use is in the [README](../README.md) and the
[guide](https://ariazonaa.github.io/onyxscan/guide.html).

## Going back to an older version

Updates never touch your settings, and before each update Onyxscan copies its files
(`settings.json`, `identity.json`, `scanner.json`) to `backups/vor-update-<time>-<version>/` in its
folder (`%APPDATA%\Onyxscan` on Windows, `~/.config/onyxscan` on Linux). To go back:

1. Download the older installer or package from the
   [Releases](https://github.com/Ariazonaa/onyxscan/releases) page and install it over the current
   one (on Windows, start it normally; it asks what to do with the newer version).
2. If the older version should also have the older settings, quit Onyxscan and copy the files from
   the newest `backups/vor-update-…` folder back into the Onyxscan folder.

Settings are read value by value: an older version keeps everything it understands, and what a
newer version stored survives when the older one saves.

## Command line

For scripts and for working on the protocol there is also the `onyxscan` command (built from
`tools/onyxscan-cli`):

```
onyxscan pair                 # add Onyxscan as a user on the scanner (see "First use")
onyxscan scan                 # once, started from the PC (color, 300 dpi, both sides)
onyxscan listen               # wait for the Scan button on the panel, scan, repeat (Ctrl+C ends)
onyxscan status               # paper loaded? button pressed?
onyxscan info                 # model, firmware and page counters (never the serial number)
onyxscan find                 # search the network for scanners
onyxscan find --all           # every reply of any ScanSnap model, redacted, to report a new model
onyxscan users                # users and profiles on the scanner (read only)
onyxscan capture analyse <file.pcapng>          # summary of a packet capture (needs no scanner)
onyxscan capture redact <in.pcapng> <out.pcapng> # copy without private data, to post in an issue
```

Options for `scan` and `listen`: `--dpi 150|200|300|600`, `--front-only`, `--gray` (the scanner
sends color, the PC converts). Common options go **before** the command, e.g.
`onyxscan --ip 192.0.2.41 scan`: `--out <dir>`, `--identity <file>`, `--ip <address>`. Exit codes:
0 ok, 2 no paper, 3 scanner not found, not reachable, busy or Onyxscan not selected, 4 other errors,
130 cancelled with Ctrl+C.

## Headless (Raspberry Pi, NAS, Docker)

`onyxscan-service` (built from `tools/onyxscan-service`) runs Onyxscan without a window on Linux
(x86_64 and ARM64), so the Scan button works with no PC switched on: each scan is prepared like in
the app and saved right away with the profile chosen on the panel, into the profile's folder (a
mounted network share works) or to Paperless-ngx. It reconnects on its own, logs to standard output
(the journal, `docker logs`) with the same redacted log as the app, and a stop lets a running scan
finish first. A scan that cannot be saved where its profile says goes into `unsaved` in the
configuration folder.

```
onyxscan-service --config /var/lib/onyxscan import backup.json --folder /srv/scans
onyxscan-service --config /var/lib/onyxscan pair     # then choose "Onyxscan" on the panel, pair again
onyxscan-service --config /var/lib/onyxscan check    # settings, profiles, secrets; no scanner needed
onyxscan-service --config /var/lib/onyxscan run      # the service itself
```

- **Settings**: `import` takes them from a backup of the desktop app (*Back up* in its settings);
  `--folder` puts every profile's scans into one folder of this machine, `--with-identity` takes
  the app's pairing too (then use only one of the two with the scanner). Or write `settings.json`
  by hand: `{"folder": "/srv/scans", "language": "de"}` is enough for the four standard profiles.
- **Secrets** (Paperless-ngx token, PDF password) never go into `settings.json`: put them into
  `secrets.json` next to it, readable by its owner only (`chmod 600`, the service refuses it
  otherwise), or into the environment as `ONYXSCAN_PAPERLESS_TOKEN` and `ONYXSCAN_PDF_PASSWORD`.
  A profile's own entry (by name) wins over the environment, which wins over the file's value for
  all profiles:

  ```json
  { "paperless_token": "...", "profiles": { "Invoices": { "paperless_token": "..." } } }
  ```
- **systemd**: [`packaging/linux/onyxscan.service`](../packaging/linux/onyxscan.service) runs it as
  its own user with `/var/lib/onyxscan` as the configuration folder (install steps at its top).
- **Docker**: [`packaging/docker/Dockerfile`](../packaging/docker/Dockerfile) builds a small image with
  Tesseract (German, English), running as a non-root user (uid 10001), volumes `/config` and
  `/scans`. It needs the host's network (`--network host`): the scanner is found by a UDP
  broadcast and is told the machine's address.

Without `--ip` the service searches the network and remembers the address it found. Exit code 2
means the configuration is wrong (the message says what); systemd does not restart it then. More
in the [guide](https://ariazonaa.github.io/onyxscan/guide.html#headless).

### Scan from phone, Mac and Linux (AirScan/eSCL)

The service also offers the scanner on the local network as an **AirScan (eSCL) scanner**, so
devices without ScanSnap software scan through Onyxscan: macOS Image Capture and Preview
(*Import from scanner*), Linux with SANE's `airscan` backend (`sane-airscan`: `scanimage -L`,
Simple Scan, Skanlite, NAPS2), phones and tablets with an eSCL scan app (on Android Mopria Scan),
and Windows 11 (*Add device* in *Printers & scanners*, best effort). They find it by multicast DNS
(`_uscan._tcp`) under the name "ScanSnap iX1600 (Onyxscan)".

- The feeder single or double sided, 150 / 200 / 300 / 600 dpi, colour, grey or black and white,
  JPEG (one per page) or PDF (one for the stack, searchable where Tesseract is installed). Pages are
  cut to the paper and turned upright as in the app; empty back sides of a double-sided scan stay
  out. Nothing is saved on the service's machine. SANE puts each page into the scan area chosen
  (by default the largest, 216 x 360 mm): choose the paper size in the scan program, such as
  `scanimage -x 210 -y 297` for A4.
- One host at a time: while any scan runs (from the button, AirScan or another computer holding
  the scanner) a new AirScan job is refused with "busy", and the Scan button waits while an
  AirScan job scans.
- **No password**: eSCL has none. Anyone on the local network can scan (with paper in the feeder)
  and fetch that scan. Nothing else is reachable: no saved files, no settings. Connections from
  outside the local network are refused, as are requests from web pages.
- Options (also as environment variables): `--escl off` (`ONYXSCAN_ESCL=off`) switches it off;
  `--escl-port` (default 8080, or a free port when 8080 is taken), `--escl-bind <address>` (only
  that address, e.g. the LAN side of a machine with several networks), `--escl-name <name>`,
  `--escl-any-source` (let in clients outside the local network, e.g. over a VPN). The UUID
  clients know the scanner by is kept in `escl.json` in the configuration folder.
- Multicast DNS needs the host's network in Docker (`--network host`, needed anyway); open TCP
  8080 and UDP 5353 in a firewall on the machine. Avahi on the same machine does not get in the
  way.

## Scripts and Home Assistant

Both the desktop app (*Settings > Automation*, off by default) and the service can tell scripts and
Home Assistant what the scanner does, scan with a profile when asked, and say when a scan is saved.
Only names, page counts, times and profiles go out, never a document's text or a file's content.

- **Local API** on `127.0.0.1:8765` with a bearer token (the app shows it once; the service writes
  it as `api_token` into `secrets.json` at its first start with `ONYXSCAN_API=on`, or takes
  `ONYXSCAN_API_TOKEN`). Requests from web pages (with an `Origin` header) are refused.

  ```
  curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8765/api/v1/status
  curl -H "Authorization: Bearer $TOKEN" -d '{"profile": "Documents"}' http://127.0.0.1:8765/api/v1/scan
  curl -N -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8765/api/v1/events
  ```

  `GET /api/v1/status`, `/profiles`, `/recent`; `POST /api/v1/scan` scans and saves with the profile
  (as the Scan button does) and answers with the files once they are saved; `/events` streams
  `scan_started`, `page`, `saved`, `scan_failed` and `scan_finished` as server-sent events. On the
  service's machine `onyxscan-service scan --profile Documents` and `onyxscan-service status` do
  the same from a shell script or a cron job. The desktop app has the API only (no command line).
- **MQTT with Home Assistant discovery** (`ONYXSCAN_MQTT=mqtt://broker:1883` or `mqtts://` for TLS,
  `ONYXSCAN_MQTT_USER`, `ONYXSCAN_MQTT_PASSWORD` or `mqtt_password` in `secrets.json`): a device
  *Onyxscan* with *Scanning*, *Paper in the feeder*, *Connected*, *Last saved*, an event entity
  (`scan_saved`, `scan_failed`) and a button per profile ("Scan: Documents") that scans with it.
  The state topic also carries `pages_total`, the pages scanned since the scanner was new.
  Topics are `onyxscan/<id>/...` with the start of the installation's UUID, never a serial number;
  `onyxscan/<id>/availability` turns `offline` when Onyxscan stops or goes away (last will).

An automation that notifies when a scan is saved, and more, is in the
[guide](https://ariazonaa.github.io/onyxscan/guide.html#automation).
