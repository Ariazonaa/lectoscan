# Lectoscan: advanced use

For scripts, servers and going back. The everyday use is in the [README](../README.md) and the
[guide](https://lectoscan.com/guide.html).

## Formerly Onyxscan

Up to 0.1.1 the app was called Onyxscan. On its first start Lectoscan takes over what Onyxscan
left behind and changes none of it:

- The app folder (`%APPDATA%\Onyxscan`, `~/.config/onyxscan`) is copied to Lectoscan's when
  Lectoscan has none yet; an existing Lectoscan folder is never overwritten. The service does the
  same for `/var/lib/onyxscan` next to `/var/lib/lectoscan`; if its user cannot read the old folder,
  copy it as root: `cp -a /var/lib/onyxscan/. /var/lib/lectoscan/ && chown -R lectoscan:lectoscan /var/lib/lectoscan`.
- PDF passwords, Paperless-ngx tokens, the API token and the MQTT password are copied in the
  credential store; Onyxscan's autostart entry is removed (Lectoscan adds its own if autostart is on).
- `ONYXSCAN_*` environment variables are read when the `LECTOSCAN_*` one is not set, and separator
  sheets with `ONYXSCAN-SPLIT` still split.
- The scanner shows Lectoscan as "Onyxscan" until *Show as Lectoscan on the scanner* in the
  Scanner card; Home Assistant gets a new device "Lectoscan" (the old one can be deleted there).
- Going back to Onyxscan 0.1.1 means installing it again; it uses its own, old folder.

## Going back to an older version

Updates never touch your settings, and before each update Lectoscan copies its files
(`settings.json`, `identity.json`, `scanner.json`) to `backups/vor-update-<time>-<version>/` in its
folder (`%APPDATA%\Lectoscan` on Windows, `~/.config/lectoscan` on Linux). To go back:

1. Download the older installer or package from the
   [Releases](https://github.com/Ariazonaa/lectoscan/releases) page and install it over the current
   one (on Windows, start it normally; it asks what to do with the newer version).
2. If the older version should also have the older settings, quit Lectoscan and copy the files from
   the newest `backups/vor-update-…` folder back into the Lectoscan folder.

Settings are read value by value: an older version keeps everything it understands, and what a
newer version stored survives when the older one saves.

## Command line

For scripts and for working on the protocol there is also the `lectoscan` command (built from
`tools/lectoscan-cli`):

```
lectoscan pair                 # add Lectoscan as a user on the scanner (see "First use")
lectoscan scan                 # once, started from the PC (color, 300 dpi, both sides)
lectoscan listen               # wait for the Scan button on the panel, scan, repeat (Ctrl+C ends)
lectoscan status               # paper loaded? button pressed?
lectoscan info                 # model, firmware and page counters (never the serial number)
lectoscan find                 # search the network and USB for scanners
lectoscan find --all           # every reply of any ScanSnap model, redacted, to report a new model
lectoscan users                # users and profiles on the scanner (read only)
lectoscan capture analyse <file.pcapng>          # summary of a packet capture (needs no scanner)
lectoscan capture redact <in.pcapng> <out.pcapng> # copy without private data, to post in an issue
lectoscan completions bash     # script for the Tab key, also zsh, fish, powershell and elvish
```

For the Tab key in bash, put `source <(lectoscan completions bash)` into `~/.bashrc`.

Options for `scan` and `listen`: `--dpi 150|200|300|600`, `--front-only`, `--gray` (the scanner
sends color, the PC converts). With a scanner on a USB cable (Windows and Linux) there is
nothing to pair: `scan`, `listen`, `status` and `info` use it by themselves when its Wi-Fi is off.
`--usb` insists on it, `--no-usb` leaves it alone; [usb.md](usb.md) has the rest. Common options go
**before** the command, e.g.
`lectoscan --ip 192.0.2.41 scan`: `--out <dir>`, `--identity <file>`, `--ip <address>`. Exit codes:
0 ok, 2 no paper, 3 scanner not found, not reachable, busy or Lectoscan not selected, 4 other errors,
130 cancelled with Ctrl+C.

<a id="saving-without-a-computer-ix1600"></a>

## Saving without a computer (iX1600, iX2500)

The iX1600 and the iX2500 can put scans into a shared folder by themselves. Lectoscan writes the folder to the touch
panel once; after that the computer can be off. In the app: Settings > Scanner > Save without a
computer. On the command line:

```
export LECTOSCAN_FOLDER_PASSWORD=...
lectoscan panel write "Document" --folder "NAS=//192.168.1.20/scans" --folder-user scanner
```

What to know:

- **The password is not safe on the scanner.** Anyone on your network can read it from there.
  Create an account on the NAS that can only write to this one folder.
- The NAS has to offer SMB 3. An IP address works best; a name has to be one the scanner can look up.
- The scanner signs in while the folder is written to it. If it cannot, Lectoscan says so and nothing
  on the panel changes.
- The files are PDFs with date and time in their name, in UTC. The scanner decides itself which back
  sides are empty; one with print shining through usually stays. Text recognition, names from the content and
  automatic turning need Lectoscan. Paper put in the usual way may arrive upside down; there is a
  switch that turns every page by 180 degrees.
- Pairing with the scanner is needed as for scanning over Wi-Fi. It does not work over USB.

On the iX2500, which Lectoscan reaches over HTTPS, a few things are different:

- The folders stand on the panel under Lectoscan's entry, next to the one profile pairing put there.
  The app's other profiles do not go on the iX2500's panel yet, so `lectoscan panel write` takes
  only one profile name besides the folders.
- Unlike the iX1600, the iX2500 does not sign in while the folder is written to it: it takes a
  wrong password without a word, and the mistake shows only when you scan. A share without an
  account (guest) does not work; the scanner leaves an empty file and the panel reports an
  authentication error.
- Files are named `DDMMYYYYhhmmss.pdf`. 600 dpi is not offered for folders; 300 dpi is written
  instead. Turning every page by 180 degrees is not supported there yet.

## Notifications on your phone

For a service nobody sits in front of: Lectoscan sends a short message when a scan fails or a document does not
arrive, if you like also for every saved document. In the app: Settings > Automation. In the web interface:
Settings. Choose a service, fill in the fields and press *Send a test message*.

| Service | What you need |
|---|---|
| ntfy | a topic. Anyone who knows it can read along, so take a long name nobody guesses. An access token only if your topic needs one. Your own server works too |
| Pushover | your user key and the API token of an application you create there |
| Gotify | the address of your server and the token of an application |
| Telegram | the token of a bot (from @BotFather) and the ID of the chat it writes to |
| Discord | the address of a webhook (channel settings > Integrations) |

The message goes through the service you choose. It holds the profile's name and what went wrong, for a saved document
its name. Pages and their text are never sent. The same message is not repeated within ten minutes.

## Scanning the next stack at once

When nobody is asked anything after a scan (the app with *Scan button: save right away*, the service, the
web interface without *Check before saving*), text recognition and saving go on behind, and the next
stack is scanned as soon as its paper is in and Scan is pressed. The pages are cut and turned before
that, which mostly happens while the paper still runs.

- One scan is saved while up to two more wait; with a third one waiting, scanning waits until there is room.
- Documents are saved in the order they were scanned, so numbers and the receipts list count on as
  before. A time in the file name is the time of saving.
- Quitting the app or stopping the service saves what waits first; the app waits at most three minutes,
  *Quit* a second time ends it at once. The pages are on the disk the whole time and are offered
  (the service: saved) at the next start.
- In the app the small window shows how the last of several scans ended. A scan that could not be saved
  opens in the main window.
- A profile that prints after saving: Lectoscan asks after the last stack, once for all of them.

## Separator sheets

A PDF profile that splits *By itself, from the text* reads every page and starts a new document at page number 1
("Page 1 of 3") or at a page with a sender, a date and a subject of its own, unless the page numbers or the same sender and date say that
the document goes on. When in doubt the pages stay together. It needs text recognition.

A PDF profile that splits *At separator sheets* starts a new document at

- a sheet that is blank on both sides,
- Lectoscan's own sheet with a QR code ([separator-sheet.pdf](separator-sheet.pdf), or *Print
  separator sheet* in the profile), which can also name the next document,
- the usual sheets of other programs: a barcode that says `PATCHT` (Code 128 or Code 39, as for
  Paperless-ngx) or the Patch T bars (four bars, at least 4 cm long, in their real size).

The sheet may lie in the feeder in any direction, a little askew, at 150 to 600 dpi, in colour or grey.
It is not saved. Sheets of other programs are taken for one only when nearly nothing else is on the
page: a title and a line or two are fine, a letter with a `PATCHT` label on it stays a page and does not
split. If the back of such a sheet is printed, the back is kept as the first page of the next document.
Patch codes other than Patch T do nothing; patch 3, which is Patch T turned round, counts as well.

## When a server or the NAS is away

When Paperless-ngx, a WebDAV server, S3 storage or a folder does not take a document, Lectoscan keeps
the finished file in `outbox` in its app folder (the service: the configuration folder) and tries
again by itself: after about 1, 5, 15 and 60 minutes, then every hour, and once at every start. You
still get the message and the copy you got before (in the profile's folder, with the service in
`unsaved`); that copy stays when the document has arrived.

- What waits is listed in the app above *Recently saved* and in the web interface on the scan page,
  with the reason and the time of the next try. *Try now* tries at once, *Discard* gives it up.
- With a wrong password or token, missing rights, a deleted profile or a file the server refuses,
  trying alone does not help: such a document waits until you save the profile again, choose *Try now*
  or restart Lectoscan. If a folder is the only place and refuses for good, the app says so at once
  and the pages stay in the window.
- A server gets the document with the address and sign-in details the profile has then.
- No file is replaced. A name from the pattern counts its number on, another one gets `-2`.
- Before every new try Lectoscan looks whether an earlier one arrived after all, so a lost answer or a
  crash makes no second copy. Only Paperless-ngx can get a file twice, while it still reads the
  first one; it refuses the second one itself unless you allow duplicates there.
- The action after saving (open, e-mail, print) does not run for a document that arrives later. The
  line in the receipts list and the contact are written then.
- Once a document is only in `outbox`, Lectoscan's list is the place to open it.

## Headless (Raspberry Pi, NAS, Docker)

`lectoscan-service` (built from `tools/lectoscan-service`) runs Lectoscan without a window on Linux
(x86_64 and ARM64) and macOS (new, not tested much yet), so the Scan button works with no PC switched on: each scan is prepared like in
the app and saved right away with the profile chosen on the panel, into the profile's folder (a
mounted network share works), to Paperless-ngx, to a WebDAV server or to S3 storage. It reconnects on its own, logs to standard output
(the journal, `docker logs`) with the same redacted log as the app, and a stop lets a running scan
finish first. A scan that cannot be saved where its profile says goes into `unsaved` in the
configuration folder. Pages not saved yet are in `rescue` there: after a crash or a power cut the next
start saves them with their profile, in the order and with the turns chosen in the browser, and says so when the scan was cut short and sheets may be missing. When it crashes three times over them, they stay in that folder.
A place that did not take a scan gets it later, see
[When a server or the NAS is away](#when-a-server-or-the-nas-is-away).

```
lectoscan-service --config /var/lib/lectoscan import backup.json --folder /srv/scans
lectoscan-service --config /var/lib/lectoscan pair     # then choose "Lectoscan" on the panel, pair again
lectoscan-service --config /var/lib/lectoscan check    # settings, profiles, secrets; no scanner needed
lectoscan-service --config /var/lib/lectoscan run      # the service itself
```

- **Settings**: `import` takes them from a backup of the desktop app (*Back up* in its settings);
  `--folder` puts every profile's scans into one folder of this machine, `--with-identity` takes
  the app's pairing too (then use only one of the two with the scanner). Or write `settings.json`
  by hand: `{"folder": "/srv/scans", "language": "de"}` is enough for the four standard profiles.
- **Secrets** (Paperless-ngx token, PDF password, WebDAV password, S3 secret key) never go into `settings.json`: put them into
  `secrets.json` next to it, readable by its owner only (`chmod 600`, the service refuses it
  otherwise), or into the environment as `LECTOSCAN_PAPERLESS_TOKEN`, `LECTOSCAN_PDF_PASSWORD`,
  `LECTOSCAN_WEBDAV_PASSWORD` (in the file: `webdav_password`) and `LECTOSCAN_S3_SECRET`
  (`s3_secret`).
  A profile's own entry (by name) wins over the environment, which wins over the file's value for
  all profiles:

  ```json
  { "paperless_token": "...", "profiles": { "Invoices": { "paperless_token": "..." } } }
  ```
- **WebDAV** (Nextcloud, ownCloud, a NAS): easiest set up in the desktop app and taken over with
  `import`. By hand, a profile in `settings.json` needs:

  ```json
  "targets": [{ "kind": "webdav" }],
  "webdav_url": "https://cloud.example/remote.php/dav/files/name",
  "webdav_user": "name",
  "webdav_folder": "Scans/Letters"
  ```

  Add `{ "kind": "folder", "path": "/srv/scans" }` in front to keep a copy here as well.
- **S3 storage** (Amazon S3, MinIO, Garage, Cloudflare R2 and others): also easiest in the desktop
  app. By hand:

  ```json
  "targets": [{ "kind": "s3" }],
  "s3": {
    "url": "https://s3.eu-central-1.amazonaws.com",
    "bucket": "my-scans",
    "folder": "Letters",
    "key_id": "access key id"
  }
  ```

  `url` is the service's address without the bucket. Add `"region"` when the service has one that
  is not in an Amazon address (Garage: usually `garage`); without it Lectoscan takes `us-east-1`.
  The key must be allowed to list the bucket and to read and write files in it.
- **Scanner password** (iX500, iX100, iX110 only, when it is not the factory one, the last four
  digits of the serial number): `scanner_password` in `secrets.json` or
  `LECTOSCAN_SCANNER_PASSWORD`; the command-line tool reads `LECTOSCAN_SCANNER_PASSWORD` too.
- **systemd**: [`packaging/linux/lectoscan.service`](../packaging/linux/lectoscan.service) runs it as
  its own user with `/var/lib/lectoscan` as the configuration folder (install steps at its top).
- **Docker**: the ready-made image `ghcr.io/ariazonaa/lectoscan-service` (amd64 and arm64, so also a
  Raspberry Pi) comes with every release; [`packaging/docker/Dockerfile`](../packaging/docker/Dockerfile)
  builds the same yourself. A small image with
  Tesseract (German, English), running as a non-root user (uid 10001), volumes `/config` and
  `/scans`. It needs the host's network (`--network host`): the scanner is found by a UDP
  broadcast and is told the machine's address.
- **Text recognition** needs Tesseract with a language (`tesseract-ocr-deu`, `tesseract-ocr-eng`).
  Without it the log warns once and the PDFs have no text. Installed while the service runs, it is
  used from the next scan on (the service looks for it again every 30 seconds); no restart needed.
  On macOS the service uses the text recognition built into macOS instead.
  Every page is read in German and English, or in the languages chosen in the settings. A page in
  another installed language (French, Spanish, Italian, Portuguese, Dutch, Polish, Swedish) is noticed
  and read again in it.
- **PaddleOCR or Tesseract**: `--ocr` (`LECTOSCAN_OCR`) chooses what reads the text.
  - `auto` (the default): PaddleOCR on Linux if its models are there and the machine (or the
    container's limit) has 2 GB of memory, otherwise Tesseract.
  - `paddle`: always PaddleOCR; the service does not start without the models.
  - `tesseract`: always Tesseract.

  PaddleOCR reads tables, coloured cells, receipts and faint print better: on made-up test pages it
  got 97.5 % of the words exactly right, Tesseract 85 %; on clean letters both are equally good. It
  needs more time and up to 700 MB of memory while it reads. A normal page took 2 to 3 seconds on
  four cores of a Ryzen 7 5700G and 3 to 10 on a Raspberry Pi 5, a full page of small print 21 there
  (Tesseract: 2 to 6, and 11). It also reads one page at a time, Tesseract up to four: long
  documents take several times as long. If it fails on a page, Tesseract reads that page. Pages are still turned
  upright by Tesseract, so keep that installed. The Docker image has the models; elsewhere put
  them into `/usr/share/lectoscan/paddle` (or the folder in `--ocr-models`, `LECTOSCAN_OCR_MODELS`):
  [`ch_PP-OCRv5_det_mobile.onnx`](https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/det/ch_PP-OCRv5_det_mobile.onnx)
  as `det.onnx` and [`latin_PP-OCRv5_rec_mobile.onnx`](https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/rec/latin_PP-OCRv5_rec_mobile.onnx)
  as `rec.onnx`. The Latin model reads German, English and most other European languages; for Cyrillic or Greek
  use that PP-OCRv5 recogniser as `rec.onnx`. The languages in the settings do not apply to it.
- **macOS**: `lectoscan-service-<version>-macos-universal` runs on Apple Silicon and Intel. It is
  not notarized: after downloading run `xattr -d com.apple.quarantine lectoscan-service-*` and
  `chmod +x lectoscan-service-*`. Without `--config` it uses the desktop app's folder
  `~/Library/Application Support/Lectoscan`, so give it its own one, for example
  `--config ~/Library/Application\ Support/Lectoscan-Service`. To start it at login, save a
  LaunchAgent as `~/Library/LaunchAgents/com.lectoscan.service.plist` and load it with
  `launchctl load ~/Library/LaunchAgents/com.lectoscan.service.plist`:

  ```xml
  <?xml version="1.0" encoding="UTF-8"?>
  <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
  <plist version="1.0">
  <dict>
    <key>Label</key><string>com.lectoscan.service</string>
    <key>ProgramArguments</key>
    <array>
      <string>/usr/local/bin/lectoscan-service</string>
      <string>--config</string><string>/Users/you/Library/Application Support/Lectoscan-Service</string>
      <string>run</string>
    </array>
    <key>RunAtLoad</key><true/>
    <key>KeepAlive</key><true/>
  </dict>
  </plist>
  ```

  macOS may ask once whether the service may use the local network: allow it, or it can't reach
  the scanner.

Without `--ip` the service searches the network and remembers the address it found. Exit code 2
means the configuration is wrong (the message says what); systemd does not restart it then. More
in the [guide](https://lectoscan.com/guide.html#headless).

### Web interface

On in the Docker image, elsewhere `--web on` (`LECTOSCAN_WEB=on`). Open `http://<address>:8766` in a
browser on the same network. The first time it asks for a code, which the service prints at its start
(`docker logs lectoscan` or `journalctl -u lectoscan`), and for a password of your choice. Then it
pairs the scanner. A new service needs no `settings.json`: it starts with the standard profiles.

- You can scan with a profile, view and download the last 50 documents, change profiles, the
  scanner's address, the language, the text recognition and AirScan, and read the log.
- In an open document the left and right arrow keys turn the pages. The colours follow the system,
  dark or light.
- With *Check before saving* the pages are shown first: turn them, leave some out, change their order,
  scan more, choose a name, then save. Until then they are only in the service's memory. When no
  browser shows them for ten minutes, or the service is stopped, they are saved as they are. A power
  cut loses them.
- A profile can save to a folder, Paperless-ngx, Nextcloud or another WebDAV server, and S3. Tokens and
  passwords typed there are written to `secrets.json` in the configuration folder and are never shown
  again. When you change a server's address, type them again.
- Profiles save below one folder: `--scans` (`LECTOSCAN_SCANS`, `/scans` in the image). The page
  cannot choose a folder outside it.
- Only addresses of the local network are answered (`--web-any-source` lifts that). The page speaks
  plain HTTP, so don't open the port to the internet; use a VPN or a proxy with HTTPS.
- Password forgotten: delete `web.json` in the configuration folder and restart the service. It then
  prints a new code.
- `--web-port` (`LECTOSCAN_WEB_PORT`) and `--web-bind` (`LECTOSCAN_WEB_BIND`) choose port and address.
- What was set with an option or in the environment wins over the page and is greyed out there.

### Scan from phone, Mac and Linux (AirScan/eSCL)

The service also offers the scanner on the local network as an **AirScan (eSCL) scanner**, so
devices without ScanSnap software scan through Lectoscan: macOS Image Capture and Preview
(*Import from scanner*), Linux with SANE's `airscan` backend (`sane-airscan`: `scanimage -L`,
Simple Scan, Skanlite, NAPS2), phones and tablets with an eSCL scan app (on Android Mopria Scan),
and Windows 11 (*Add device* in *Printers & scanners*, best effort). They find it by multicast DNS
(`_uscan._tcp`) under the model's name, such as "ScanSnap iX1600 (Lectoscan)". Before the first
connection to the scanner it is "ScanSnap (Lectoscan)"; the model's name comes with the next start.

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
- A profile that scans as soon as paper is in the feeder waits while another device is using the
  scanner: for five minutes after it was opened there or scanned with. Open the scan app and
  choose the scanner first, then put the paper in. The Scan button always works.
- Options of the service (also as environment variables): `--escl off` (`LECTOSCAN_ESCL=off`) switches it off;
  `--escl-port` (default 8080, or a free port when 8080 is taken), `--escl-bind <address>` (only
  that address, e.g. the LAN side of a machine with several networks), `--escl-name <name>`,
  `--escl-any-source` (let in clients outside the local network, e.g. over a VPN). The UUID
  clients know the scanner by is kept in `escl.json` in the configuration folder.
- **In the desktop app** the same is a switch under *Settings > Automation*, off by default. It runs
  while Lectoscan runs (also in the notification area) and keeps the same rules: the pages go only
  to the device that asked, not into the window, a folder or *Recently saved*; the window shows that
  a scan runs. An empty port means 8080 or a free one. The name says which computer offers the
  scanner, such as "ScanSnap iX1600 (Lectoscan, OFFICE)", so the app and a service in one network
  can be told apart. Each keeps its own `escl.json`; it is not part of a backup, so another computer
  shows up as another scanner. After importing a backup AirScan is off until you switch it on; the
  port is kept.
- **Windows firewall**: Lectoscan changes no firewall rules. When Windows asks, allow it for private
  networks only. If no device finds the scanner: the network must be set to *Private* (*Settings >
  Network & internet*), and Lectoscan ticked for *Private* under *Allow an app through Windows
  Firewall*. An earlier *Cancel* leaves a rule that blocks it. Changing this needs administrator
  rights. A VPN that blocks the local network also hides the scanner.
- **macOS**: allow Lectoscan under *System Settings > Privacy & Security > Local Network* (macOS 15
  and later), and incoming connections if the macOS firewall is on and asks.
- **Linux**: open the AirScan port (TCP; choose a fixed one) and UDP 5353, for example
  `sudo ufw allow 8080/tcp` and `sudo ufw allow 5353/udp`.
- Multicast DNS needs the host's network in Docker (`--network host`, needed anyway); open TCP
  8080 and UDP 5353 in a firewall on the machine. Avahi on the same machine does not get in the
  way.

## Flatpak (Linux)

The Flatpak is a file with the releases, it is not on Flathub:

```
flatpak install --user Lectoscan_<version>_x86_64.flatpak
```

Text recognition (German, English, French, Spanish, Italian) and Poppler are inside. Some things differ from
the packages:

- It does not update itself. Download the new file and install it the same way.
- Printing from Lectoscan does not work. Open the PDF and print from there.
- Scanners through SANE do not work, network scanners with AirScan do.
- A ScanSnap on USB needs the [udev rule](usb.md#linux-access-to-the-scanner) on your system.
- Lectoscan can save to your home folder and to drives under `/media`, `/run/media` and `/mnt`. For another
  folder run `flatpak override --user --filesystem=/path com.lectoscan.Lectoscan`.
- It has its own settings. To take them along from the `.deb` or `.rpm`, make a backup there and restore it here.

`packaging/flatpak/build.sh` builds it from the `.deb`.

## Scanners of other makers

Lectoscan can scan with network scanners and multifunction printers of other makers that speak AirScan
(eSCL), on every system and without a driver. Tried with simulators only, among them models of an HP, a
Kyocera and a Xerox device; if yours works or does not, please write an issue.

- App and web interface: Settings > Other scanners > Search, or type the scanner's address.
- Service: `lectoscan-service --sane 192.168.1.20` (or `LECTOSCAN_SANE`). It is remembered; `off` goes back to
  the ScanSnap. The scanner has to be on the first time.
- In Docker the search only works with `--network host`. Otherwise type the address.
- The feeder is used when paper is in it, else the glass: lay on a page, scan, lay on the next one, press
  *Next page*, and save at the end. All pages become one PDF.
- A feeder for one side: scan the fronts, turn the whole stack over without sorting it, and press *Scan the
  backs*. Every back goes behind its front. When the numbers differ, nothing is mixed.
- Their own Scan button does not work. A profile that scans as soon as paper is in does, when the scanner tells
  that paper is in its feeder.
- Pages are not cut to the paper yet. Choose the paper size in the same place (`sane_paper` in settings.json:
  `a4`, `letter`, `legal`, `full`).
- Only addresses of the local network are asked. The certificate of a scanner with HTTPS is not checked: it makes
  its own.

### Linux: scanners SANE knows

Lectoscan can use the scanners that SANE knows, over USB and in the network. SANE itself is not part
of Lectoscan: install `libsane1` (Debian, Ubuntu) or `sane-backends` (Fedora, Arch), and
`sane-airscan` for network scanners. If `scanimage -L` lists your scanner, Lectoscan finds it too.

In the app: *Settings > Scanner > Other scanners > Search*, then choose it. Choose *ScanSnap* there to
go back. For the service:

```
lectoscan-service scanners                         # name and model of each scanner
lectoscan-service --sane "airscan:e0:My Scanner"   # remembered; "off" goes back
```

- Start the scan in the app, in the web interface or over the API. The scanner's own button does
  nothing here.
- The feeder is used first, the glass when there is no paper in it.
- The scanner does not say where the paper ends: choose the paper size next to it (the service takes
  it from `sane_paper` in settings.json: `a4`, `letter`, `legal`, `full`). Pages are not cut to the
  paper automatically.
- The Docker image has no SANE.

## Scripts and Home Assistant

Both the desktop app (*Settings > Automation*, off by default) and the service can tell scripts and
Home Assistant what the scanner does, scan with a profile when asked, and say when a scan is saved.
Only names, page counts, times and profiles go out, never a document's text or a file's content.

- **Your own script after saving.** App: *After saving > Open with* in the profile, and choose the script
  (Windows: a PowerShell script `.ps1`; Linux and macOS: an executable file). Service: `--after-save
  /path/to/script` (`LECTOSCAN_AFTER_SAVE`), for every document of every profile. The document's files are
  the arguments (none when it went to a server only). The service also sets `LECTOSCAN_NAME`,
  `LECTOSCAN_PROFILE`, `LECTOSCAN_PAGES`, `LECTOSCAN_TIME` (UTC) and, when it was sent there,
  `LECTOSCAN_PAPERLESS_TASK`, `LECTOSCAN_WEBDAV` and `LECTOSCAN_S3`. It runs one document after the other,
  ends a script after 10 minutes and logs when one fails; the scan is saved either way. The web interface
  cannot choose the script. In Docker, mount it and make it executable for user 10001. A name can come from
  the letter: put `"$1"` in quotes.

  ```sh
  #!/bin/sh
  # /config/after.sh: a copy of every document per year
  mkdir -p "/scans/archive/$(date +%Y)" && cp -- "$@" "/scans/archive/$(date +%Y)/"
  ```
- **Local API** on `127.0.0.1:8765` with a bearer token (the app shows it once; the service writes
  it as `api_token` into `secrets.json` at its first start with `LECTOSCAN_API=on`, or takes
  `LECTOSCAN_API_TOKEN`). Requests from web pages (with an `Origin` header) are refused.

  ```
  curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8765/api/v1/status
  curl -H "Authorization: Bearer $TOKEN" -d '{"profile": "Documents"}' http://127.0.0.1:8765/api/v1/scan
  curl -N -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8765/api/v1/events
  ```

  `GET /api/v1/status`, `/profiles`, `/recent`; `POST /api/v1/scan` scans and saves with the profile
  (as the Scan button does) and answers with the files once they are saved; `/events` streams
  `scan_started`, `page`, `saved`, `scan_failed` and `scan_finished` as server-sent events. On the
  service's machine `lectoscan-service scan --profile Documents` and `lectoscan-service status` do
  the same from a shell script or a cron job. The desktop app has the API only (no command line).
- **Text for finished PDFs**: `POST /api/v1/ocr` takes a scanned PDF from any program and gives it back
  searchable. The app has it under **Recently saved > Make a PDF searchable**, the web interface on its
  first page.

  ```
  curl -H "Authorization: Bearer $TOKEN" --data-binary @scan.pdf -o searchable.pdf \
    "http://127.0.0.1:8765/api/v1/ocr?language=fra"
  ```

  `language` is optional (Tesseract codes, on Windows and macOS tags such as `fr-FR`; several with
  commas). The original stays in the file byte for byte, the text is added behind it, which a digital
  signature shows as a change. Pages that have text already are left alone, as are pictures packed with
  JBIG2 or JPEG 2000. The headers `Lectoscan-Pages`, `Lectoscan-Pages-Read` and
  `Lectoscan-Pages-With-Text` say what was done. Files up to 200 MB, none with a password. One file is read at a time and three
  more wait; after that the answer is 503. Hanging up stops the reading.
- **MQTT with Home Assistant discovery** (`LECTOSCAN_MQTT=mqtt://broker:1883` or `mqtts://` for TLS,
  `LECTOSCAN_MQTT_USER`, `LECTOSCAN_MQTT_PASSWORD` or `mqtt_password` in `secrets.json`): a device
  *Lectoscan* with *Scanning*, *Paper in the feeder*, *Connected*, *Last saved*, an event entity
  (`scan_saved`, `scan_failed`) and a button per profile ("Scan: Documents") that scans with it.
  The state topic also carries `pages_total`, the pages scanned since the scanner was new.
  Topics are `lectoscan/<id>/...` with the start of the installation's UUID, never a serial number;
  `lectoscan/<id>/availability` turns `offline` when Lectoscan stops or goes away (last will).

An automation that notifies when a scan is saved, and more, is in the
[guide](https://lectoscan.com/guide.html#automation).
