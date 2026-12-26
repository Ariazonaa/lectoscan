# Supporting scanners of other brands

Research note, 2026-12-13. Question: how can Lectoscan, which today speaks the private ScanSnap iX1600
protocol, also drive scanners of other brands and generic scanners? Which routes exist, how far do
they reach, how much work are they, and what may we use given that Lectoscan is `MIT OR Apache-2.0`?

Certainty marks after a claim:
**[H]** read in a primary source (spec, vendor doc, source code, licence file);
**[M]** secondary source or my inference from a primary source;
**[L]** unverified, a guess that must be tested.

## Short answer

1. **eSCL (AirScan) client in Rust**: cross-platform, pure network, no drivers, permissive
   references exist. Reaches most network MFPs from 2015 on; few dedicated document scanners.
   No scan button. Do this first.
2. **WIA 2.0 on Windows**: one API reaches every scanner with a vendor WIA driver, plus WSD and
   (Mopria-certified) eSCL devices through Windows' inbox drivers. It has button events. Do this second.
3. **SANE on Linux** (libsane loaded at runtime): about 1,800 supported models plus eSCL/WSD through
   sane-airscan. Buttons only as polled "sensor" options. Done first after all (crate
   `lectoscan-sane`), without buttons.
4. **Native WSD-Scan**: only worth it for WSD-only devices on Linux and for the device-initiated
   "Scan to computer" event (`ScanAvailableEvent`). On Windows, WIA already covers WSD.
5. **Vendor button protocols** (Brother brscan-skey, HP WalkupScanToComp): add-ons on top of 1 or 3
   to get the panel button. Brother first.
6. **TWAIN**: last. Mostly 32-bit drivers, needs a separate 32-bit worker process. Only for
   scanners that have no usable WIA driver.

## Comparison

| Route | Reach | Scan button | Windows | Linux | Licence situation for us | Effort (rough) |
|---|---|---|---|---|---|---|
| eSCL / AirScan | Most network MFPs of Brother, Canon, Epson, HP, Kyocera, Lexmark, Ricoh, Xerox and others; few document scanners | No standard event; workarounds (ADF polling, vendor protocols) | Yes (own client) | Yes (own client) | Spec free but under a confidential licence; MIT/Apache/BSD code exists (escl-rs, stapelberg/airscan, go-mfp) | 1 to 2 weeks |
| WIA 2.0 | Every scanner with a WIA driver (logo requirement since 2010) + inbox WSD + inbox eSCL for Mopria-certified devices | Yes, `WIA_EVENT_SCAN_IMAGE` etc. | Yes | No | Windows API via `windows` crate (MIT/Apache); no third-party code | 2 to 3 weeks |
| SANE (libsane) | ~1,800 models rated Basic or better in sane-backends 1.4.0, plus eSCL/WSD via sane-airscan, plus vendor backends | Polled sensor options, backend-specific | No | Yes | Load system libsane at runtime; SANE linking exception; never copy backend code | 1 to 2 weeks |
| WSD-Scan (native) | Office MFPs (Kyocera, Ricoh, Xerox, Epson, Brother, HP, Samsung…); some document scanners are WSD-only | Yes, `ScanAvailableEvent` | Possible, but WIA covers it | Yes | MS docs public; open implementations are GPL-3 (Python); go-mfp is BSD-2 | 3 to 4 weeks |
| TWAIN | Nearly every Windows scanner driver | Driver-specific, mostly via vendor tools | Yes (32-bit worker) | (only via SANE) | DSM is LGPL: ship the DLL unmodified and separate | 3 to 5 weeks |
| Brother brscan-skey | Brother network devices | Yes (SNMP register + UDP 54925) | Yes | Yes | Reverse-engineered notes; MIT C implementation exists (archived) | ~1 week on top of eSCL |
| HP WalkupScanToComp | HP MFPs | Yes (register + long-poll `/EventMgmt/EventTable`) | Yes | Yes | MIT Node.js implementation exists | ~1 week on top of eSCL |

Effort assumes the existing document pipeline (crop, rotate, blank pages, PDF) is reused unchanged
and only a new "page source" is added. Estimates are mine **[L]**.

## Architecture prerequisite

Today the iX1600 code (`lectoscan-net`) is the only page source. Before any second route, split out a
small backend trait, roughly: `discover()`, `capabilities()`, `scan(settings) -> stream of pages`,
`events() -> stream of button/paper events`, plus a capability flag "has button". The iX1600 becomes one
implementation, each route below another. The document pipeline (`lectoscan-doc`) stays as it is; it
already takes JPEG pages. Settings that a backend cannot do (for example gray on the iX1600) stay as
PC-side conversions, as now.

---

## 1. eSCL / AirScan

### What it is

- HTTP + XML protocol, originally from HP (the XML namespace is still
  `http://schemas.hp.com/imaging/escl/2011/05/03`), adopted by Apple as AirScan / "AirPrint
  scanning" and published by the Mopria Alliance as the "Mopria eSCL Specification"
  **[H]** <https://writeups.csirt.muni.cz/content/blog/escl/> (namespace in the example payload),
  <https://mopria.org/specifications>.
- Discovery via mDNS/DNS-SD service types `_uscan._tcp` (HTTP) and `_uscans._tcp` (HTTPS)
  **[H]** <https://manpages.debian.org/man/sane-escl>.
- Flow: `GET /eSCL/ScannerCapabilities`, `GET /eSCL/ScannerStatus`, `POST /eSCL/ScanJobs` with a
  `scan:ScanSettings` body → `201 Created` + `Location: /eSCL/ScanJobs/{id}`, then
  `GET {Location}/NextDocument` repeatedly until 404 (pull scan) **[H]**
  <https://writeups.csirt.muni.cz/content/blog/escl/>, <https://github.com/stapelberg/airscan/blob/master/airscan.go>.
  Some scanners answer 503 on `NextDocument` for a while and must be retried **[H]** (comment and
  retry loop in the same file).
- Works over USB too, through IPP-over-USB (`ipp-usb` daemon on Linux, BSD-2) **[H]**
  <https://github.com/alexpevzner/sane-airscan>, <https://github.com/OpenPrinting/ipp-usb>.
- Windows 10/11 (June 2022 update or later) installs Mopria-certified scanners with an inbox driver,
  so they also appear in WIA **[H]** <https://mopria.org/scan-with-windows>. Not every Mopria
  printer has a certified scanner part **[M]** (user report)
  <https://learn.microsoft.com/en-us/answers/questions/5806349/printer-scanning-ability-not-recognized-even-thoug>.

### Specification and its licence

- The Mopria eSCL spec is free to download after accepting the "Mopria Alliance eSCL Scan Technical
  Specification License Agreement": no charge, internal use to implement the spec, **no
  redistribution, no derivative works, treated as confidential, no patent licence, no use of the
  Mopria name or logo without certification** **[H]** <https://mopria.org/spec-download>.
  Consequence for us: we may implement from it, but must not commit the PDF or long excerpts to the
  (later public) repo, and must not call Lectoscan "Mopria" anything.
- Apple publishes no separate AirScan spec; Apple keeps a list of AirPrint devices which also
  contains pure printers **[M]** (as stated by sane-airscan) <https://support.apple.com/en-us/HT201311>.
- ChromeOS's "Compatible Scanner" spec is a public summary of what a good eSCL scanner must do
  (HTTPS via `_uscans`, at least one of platen/ADF simplex/ADF duplex, 75 to 600 dpi, B/W, gray8 or
  RGB24; duplex pages must arrive correctly oriented) **[H]**
  <https://developers.google.com/chromeos/peripherals/cc-scanner-v1>.

### Features available

From the fields that NAPS2's eSCL client models (a good proxy for what devices really expose)
**[H]** <https://github.com/cyanfish/naps2/tree/master/NAPS2.Escl>:

- Capabilities: make/model, serial, UUID, admin URL, icon, separate caps for **Platen, ADF simplex,
  ADF duplex**, each with setting profiles (color modes, resolutions, formats), min/max width and
  height, compression range.
- Scan settings: region (width/height/offsets), **DocumentFormat** (`image/jpeg`, `application/pdf`,
  `image/png` depending on device), input source, X/Y resolution, **ColorMode** (`BlackAndWhite1`,
  `Grayscale8`, `RGB24`), **Duplex**, brightness, contrast, threshold, compression factor.
- Status: scanner state, job states, and **AdfState** with values such as `ScannerAdfLoaded`,
  `ScannerAdfEmpty`, `ScannerAdfJam`, `ScannerAdfMispick`, `ScannerAdfHatchOpen`,
  **`ScannerAdfMultipickDetected`** (double feed) **[H]**
  <https://github.com/cyanfish/naps2/blob/master/NAPS2.Escl/EsclAdfState.cs>.
- Security: endpoints usually have no authentication; push mode (`pwg:DestinationUri`) exists in the
  protocol **[H]** <https://writeups.csirt.muni.cz/content/blog/escl/>; how many devices implement
  push mode is unknown **[L]**.

### Scan button

- eSCL has **no standard "scan to computer" event** that a PC can subscribe to. ChromeOS even
  requires vendors to mark front-panel/"scan to computer" functions as unsupported **[H]**
  <https://developers.google.com/chromeos/peripherals/cc-scanner-v1>. I found no source describing a
  standard eSCL button event **[M]**.
- How others handle it:
  - **ADF polling**: poll `ScannerStatus` and start when `AdfState` turns `ScannerAdfLoaded`
    (auto-scan on paper insert, like ScanSnap's auto-start). NAPS2 marks eSCL as able to check
    whether the feeder has paper (`CanCheckIfFeederHasPaper = true`) **[H]**
    <https://github.com/cyanfish/naps2/blob/master/NAPS2.Sdk/Scan/Internal/Escl/EsclScanDriver.cs>.
    Whether a given device reports `AdfState` reliably is device-dependent **[L]**.
  - **Vendor protocols** on top of eSCL: HP WalkupScanToComp, Brother brscan-skey (section 5).
  - **WSD `ScanAvailableEvent`** on devices that speak both protocols (section 2).

### Reach

- sane-airscan's tested list has 203 device rows; 139 work in eSCL mode, 95 in WSD mode. Rows per
  brand: HP 59, Canon 48, Brother 32, Epson 26, Xerox 8, Kyocera 7, Lexmark 6, Samsung 5, OKI 4,
  Dell 4, Pantum 2, Ricoh 2, Sharp 1, Panasonic 1 **[H]** (counted from the README table on
  2026-12-13) <https://github.com/alexpevzner/sane-airscan>.
- sane-escl (the eSCL backend inside sane-backends) names Brother DCP/HL, Canon PIXMA/imageRUNNER,
  Epson EcoTank/ET, HP DeskJet/LaserJet/OfficeJet, Ricoh SP 3710S, Xerox VersaLink C7220 as
  examples **[H]** <https://manpages.debian.org/man/sane-escl>.
- **Dedicated document scanners are the weak spot**: Brother ADS-4300N supports eSCL and WSD, but
  Brother ADS-2700W and Epson WorkForce ES-580W are WSD-only in that table (ES-580W has WSD off by
  default) **[H]** <https://github.com/alexpevzner/sane-airscan>. HP ScanJet Pro 2000 s2/3500 fn1/4500
  fn1 work via eSCL (the first two over IPP-over-USB) **[H]** (same table). Brother markets AirPrint
  scanning for the ADS-4700W **[H]** <https://brother-usa.com/products/ADS4700W>. Canon
  imageFORMULA, Fujitsu/Ricoh fi and ScanSnap: no eSCL found **[M]** (absent from the tables).
- Older Canon BJNP-only models and newer Canon devices without BJNP: eSCL is the suggested path
  **[M]** <https://man.archlinux.org/man/sane-pixma.5.en>.

### Code we can learn from or use

| Project | Language | Licence | Use for us |
|---|---|---|---|
| [escl-rs](https://github.com/xJonathanLEI/escl-rs) (crate `escl` 0.3.0) | Rust | MIT OR Apache-2.0 **[H]** | Can be used or vendored. Discovery, caps, status, pull scan; no push; small (5 source files); depends on reqwest 0.11, serde-xml-rs 0.6, mdns 3 **[H]** (Cargo.toml). 3 stars, last push 2024-10 **[H]**. Probably better to write our own thin client with it as a reference. |
| [stapelberg/airscan](https://github.com/stapelberg/airscan) | Go | Apache-2.0 **[H]** | Clean small reference client (platen + ADF), may be ported with notice. |
| [OpenPrinting/go-mfp](https://github.com/OpenPrinting/go-mfp) | Go | BSD-2-Clause **[H]** | By the sane-airscan author: "fairly complete eSCL and WSD WS-Scan implementations", DNS-SD and WS-Discovery, plus an **MFP simulator** (work in progress) **[H]**. Best permissive reference, and a test device without hardware. |
| [NAPS2.Escl](https://github.com/cyanfish/naps2/tree/master/NAPS2.Escl) (+ `.Server`, `.Usb`) | C# | LGPL-2.1-or-later **[H]** | Read for behaviour only, do not port code. NAPS2.Escl.Server shares any scanner as eSCL, useful as a test target. |
| [sane-airscan](https://github.com/alexpevzner/sane-airscan) | C | GPL-2.0-or-later with a linking exception for the library **[H]** (LICENSE) | Read for quirks, do not copy. Usable at runtime on Linux through libsane. |
| [escl-scan](https://docs.rs/escl-scan) crate | Rust | GPL-3.0 **[M]** | Do not use. |
| [AirSane](https://github.com/SimulPiscator/AirSane) | C++ | GPL-3.0 **[H]** | Runs separately: exposes any SANE scanner as eSCL. A user could run it on a Linux box/Pi and Lectoscan's eSCL client then reaches that scanner. |

### Effort

1 to 2 weeks **[L]**: mDNS discovery (e.g. `mdns-sd` crate), HTTP client (tokio is already in the
workspace; reqwest or hyper), XML (quick-xml/serde), caps → UI mapping, job loop, cancel, ADF errors,
HTTPS with self-signed certs, and a test against go-mfp or NAPS2's eSCL server. Pages arrive as JPEG
(or PDF) and go straight into the existing pipeline.

---

## 2. WSD-Scan (Web Services for Devices, WS-Scan)

### What it is

- Microsoft "Scan Service Definition Version 1.0" (WS-Scan), contributed to the Printer Working Group
  (PWG) in 2008 **[H]**
  <https://news.microsoft.com/source/2008/05/29/microsoft-contributes-web-services-protocol-to-broaden-interoperability/>.
  The contribution article states no licence terms **[H]** (same page).
- SOAP 1.2 over HTTP with WS-Addressing and WS-Eventing; discovery via WS-Discovery (UDP multicast
  3702) **[M]**. Element reference on Microsoft Learn: scanner description/configuration/status
  elements, job and document elements, operation elements and error codes, event elements **[H]**
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/image/scan-service--ws-scan--schema>.
- The full spec was a download "Scan Service Definition V1.0 for Web Services on Devices" (zip,
  2012) on an archived MSDN page, under Microsoft's technical documentation licence **[M]**
  <https://msdn.microsoft.com/library/windows/hardware/gg463146.aspx>.
- Windows has an inbox WIA class driver for WSD scanners (`WSDScan.sys`), translating WIA calls to WSD
  **[H]** <https://learn.microsoft.com/en-us/windows-hardware/drivers/image/wia-with-web-services-for-devices>.

### Scan button: `ScanAvailableEvent`

- This is the strongest reason for WSD. A client subscribes with `wse:Subscribe` to the scan service,
  filter `ScanAvailableEvent`, and includes one or more `wscn:ScanDestination` elements
  (`ClientDisplayString` shown on the device panel, `ClientContext`). When the user picks that
  destination on the panel and presses Scan, the device sends `ScanAvailableEvent` (with
  `ClientContext` and `ScanIdentifier`) to the client's `NotifyTo` address; the client then creates the
  scan job **[H]** <https://learn.microsoft.com/en-us/windows-hardware/drivers/image/scanavailableevent>.
  Subscriptions expire and must be renewed (example uses 30 h) **[H]** (same page).
- On Windows, the inbox WSD driver turns the event into a WIA scan event and exposes the chosen input
  source via `WIA_DPS_SCAN_AVAILABLE_ITEM` **[H]**
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/image/identifying-the-input-source-for-a-scan-event>.
  So on Windows we get the WSD button through WIA (section 4) without speaking WSD ourselves.
- Needs an inbound HTTP listener on the PC (firewall rule) **[M]**. Whether our own subscription
  coexists with Windows' own subscription for the same device (two PC entries on the panel?) is
  untested **[L]**.

### Quirks

- Some devices need WSD enabled in the web console first; some (Kyocera, some Epson) need a
  front-panel action even for PC-started WSD scans (Kyocera: Send → WSD Scan → From Computer)
  **[H]** <https://github.com/alexpevzner/sane-airscan> (notes section).
- A sane-airscan discussion states WSD scans, unlike eSCL, often need to be started on the device
  front panel **[M]** <https://lists.alioth.debian.org/pipermail/sane-devel/2020-March/037630.html>.
- WSD devices cannot be used over IPP-over-USB **[H]** <https://github.com/alexpevzner/sane-airscan>.

### Reach

95 of 203 rows in sane-airscan's list work in WSD mode; 32 rows work with both **[H]** (counted).
Important for us: some **document scanners are WSD-only** (Brother ADS-2700W, Epson ES-580W) **[H]**
(same table).

### Open implementations

| Project | Licence | Note |
|---|---|---|
| [sane-airscan](https://github.com/alexpevzner/sane-airscan) | GPL-2.0+ (linking exception) **[H]** | Pull scan only; I found no device-initiated support **[M]**. |
| [OpenPrinting/go-mfp](https://github.com/OpenPrinting/go-mfp) `proto/wsscan`, `proto/wsd` | BSD-2-Clause **[H]** | Permissive reference, also WS-Discovery. |
| [Tobag/wsd-scan](https://github.com/Tobag/wsd-scan) | GPL-3.0 **[H]** | Python push-scan receiver: subscribes to `ScanAvailableEvent`, HTTP listener on port 6666; tested on HP Laser MFP 137fnw, Samsung M288x, HP Color Laser MFP 179fnw **[H]**. Behaviour reference only. |
| [roncapat/WSD-python](https://github.com/roncapat/WSD-python) | GPL-3.0 **[H]** | Archived 2026-12-10; daemon/SANE backend were only goals **[H]**. |

### Effort

3 to 4 weeks **[L]**: WS-Discovery, SOAP envelopes, `GetScannerElements`, `CreateScanJob`,
`RetrieveImage` (multipart MTOM/XOP response **[M]**), WS-Eventing subscribe/renew/unsubscribe, event
sink HTTP server, per-vendor quirks. Recommended only for Linux and only after eSCL and SANE, because
on Linux sane-airscan already gives WSD pull scanning, and on Windows WIA covers WSD including the
button.

---

## 3. SANE on Linux

### What it is

- C API plus backends; the SANE API and network protocol are considered public domain, the standard
  lives at <https://gitlab.com/sane-project/standard> **[H]**
  <https://gitlab.com/sane-project/backends/-/raw/master/LICENSE>.
- sane-backends 1.4.0 device table: 834 entries "Good", 827 "Complete", 132 "Basic", 26 "Minimal",
  511 "Untested", 481 "Unsupported" **[H]** (counted in
  <https://sane-project.gitlab.io/website/sane-backends.html>). So roughly 1,800 supported entries,
  before counting eSCL/WSD devices through sane-airscan and vendor backends (Brother brscan, Epson
  epsonscan2, Canon, …).
- The `fujitsu` backend lists ScanSnap iX1600, iX1500, iX500, iX100, S1300i, … with status "Good"
  (USB) **[H]** (same page). That is an alternative way to reach other ScanSnap models over USB.
- Network: `saned` speaks the SANE network protocol (RPC calls `SANE_NET_INIT`, `SANE_NET_OPEN`, …;
  IANA port 6566 **[M]**) **[H]** <https://sane-project.gitlab.io/standard/net.html>. A Rust client
  for it would reach any scanner shared by a Linux box, also from Windows **[M]**.

### Licence

- Backend libraries are GPL with an exception: linking against such a library does not affect the
  licence of the program; not all backends apply the exception, and some have extra constraints
  **[H]** <https://gitlab.com/sane-project/backends/-/raw/master/LICENSE>, SPDX
  <https://spdx.org/licenses/SANE-exception>.
- For us: **load the system `libsane.so.1` at runtime** (dlopen, e.g. `libloading`) and declare our
  own FFI types from the public-domain standard. Do not bundle libsane or backends in the AppImage
  (that would be distributing GPL binaries, with source obligations) **[M]**. Do not copy backend or
  frontend code.

### How other apps embed it

- **Simple Scan** (GNOME, GPL-3.0): links libsane directly and runs `Sane.init/open/start/read` on a
  dedicated scan thread **[H]**
  <https://github.com/GNOME/simple-scan/blob/master/src/scanner.vala> (lines with `Sane.open`,
  `new Thread<void*>.try ("scan-thread", ...)`).
- **NAPS2** (C#): P/Invoke wrapper over libsane (`SaneNativeLibrary`, system / bundled / Flatpak
  installations) and runs SANE in a **worker process**; a source comment notes a crash that is
  "okay because we're in a worker process" **[H]**
  <https://github.com/cyanfish/naps2/blob/master/NAPS2.Sdk/Scan/Internal/Sane/SaneScanDriver.cs>.
- **gscan2pdf** (Perl, GPL-3.0): uses Perl SANE bindings **[M]**.
- Lesson: run libsane in a separate helper process (our own binary, MIT) so a crashing backend does
  not take down the tray app **[M]**.

### Rust crates

- `libsane` (safe wrapper over `sane-sys`, needs libclang at build time) **[M]** <https://docs.rs/libsane>.
- `sane-scan` 0.1.2 (2023) **[M]** <https://lib.rs/crates/sane-scan>.
  Licences not checked here; for runtime loading our own ~300-line FFI module is simpler **[L]**.

### Scan button

- SANE has no event API. Backends expose buttons as read-only "sensor" options (`scan`, `email`,
  `button-1`, …) that must be polled; names differ per backend. Example: pixma has
  `button-controlled`, `button-1`, `button-2` **[H]** <https://man.archlinux.org/man/sane-pixma.5.en>.
  Tools like scanbd/insaned poll these **[M]**. Polling keeps the device open, which blocks other
  programs **[M]**.

### Effort

1 to 2 weeks **[L]** for discovery, option mapping (source, mode, resolution, duplex vary by backend;
NAPS2 has a whole option matcher for this **[H]**
<https://github.com/cyanfish/naps2/tree/master/NAPS2.Sdk/Scan/Internal/Sane>), frame reading,
helper process. Another week for button polling for a few well-known backends.

---

## 4. WIA 2.0 and TWAIN on Windows

### WIA 2.0

- Reach: WIA 2.0 has been a logo requirement for locally connected scanners since June 2010 **[M]**
  (Microsoft blog) <https://blogs.windows.com/windowsdeveloper/2013/12/16/developing-apps-that-use-image-scanners-in-windows-8-1/>.
  Plus the inbox WSD class driver **[H]**
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/image/wia-with-web-services-for-devices>
  and the inbox driver for Mopria-certified eSCL scanners **[H]** <https://mopria.org/scan-with-windows>.
  In practice: Brother, Canon, Epson, HP, Kyocera, Ricoh/Fujitsu fi (PaperStream IP), … all ship WIA
  drivers **[M]**.
- Rust access: `windows` crate module `Win32::Devices::ImageAcquisition` has `IWiaDevMgr2`,
  `IWiaItem2`, etc. **[H]**
  <https://microsoft.github.io/windows-docs-rs/doc/windows/Win32/Devices/ImageAcquisition/index.html>.
  Lectoscan already depends on `windows` 0.62 **[H]** (workspace).
- Buttons: `IWiaDevMgr2::RegisterEventCallbackInterface` delivers events to a running app;
  `WIA_EVENT_SCAN_IMAGE` (and `_IMAGE2.._IMAGE4` for multi-button scanners), plus
  `WIA_EVENT_FEEDER_LOADED`, `WIA_EVENT_DEVICE_CONNECTED` etc. **[H]**
  <https://learn.microsoft.com/en-us/windows/win32/wia/-wia-wia-event-identifiers>,
  <https://learn.microsoft.com/en-us/windows/win32/api/wia_xp/nf-wia_xp-iwiadevmgr-registereventcallbackinterface>.
  `RegisterEventCallbackProgram` (launch a non-running app) exists only for backward compatibility
  **[H]** (same). Whether a driver signals button events is driver-dependent **[M]**.
- Simpler but weaker alternative: WinRT `Windows.Devices.Scanners.ImageScanner` (flatbed/feeder
  configuration, `ScanFilesToFolderAsync` to JPG/PNG/PDF/TIFF) **[H]**
  <https://learn.microsoft.com/en-us/uwp/api/windows.devices.scanners.imagescanner>. Built on WIA, only
  locally installed WIA 2.0 devices, no button events **[H]**
  <https://learn.microsoft.com/en-us/windows/uwp/devices-sensors/scan-from-your-app>. Good for a first
  prototype in days, not as the final route **[M]**.
- How NAPS2 does it: own WIA wrapper library (`NAPS2.Wia`), tries WIA 2.0 and falls back to WIA 1.0
  on `E_INVALIDARG` **[H]**
  <https://github.com/cyanfish/naps2/blob/master/NAPS2.Sdk/Scan/Internal/Wia/WiaScanDriver.cs>.
- Caveat: Windows 11 24H2 / Windows Protected Print broke scanning on some MFPs for weeks (early
  2025) **[H]**
  <https://openprinting.github.io/OpenPrinting-News-Windows-Protected-Print-vs.-Scanning-under-Windows>.
  Our own eSCL client is independent of that.
- Effort: 2 to 3 weeks **[L]** (COM threading, property mapping, `IWiaTransferCallback`, feeder/duplex,
  events, device selection UI).

### TWAIN

- The Data Source Manager is open source under LGPL (2.1-or-later per AUR), 32- and 64-bit builds,
  now on GitHub **[M]** <https://github.com/twain/twain-dsm>, <https://sourceforge.net/projects/twain-dsm/>.
- Most TWAIN drivers are 32-bit: NAPS2 runs TWAIN in a **32-bit worker process** and refuses 32-bit
  DSM from a 64-bit process **[H]**
  <https://github.com/cyanfish/naps2/blob/master/NAPS2.Sdk/Scan/Internal/Twain/TwainScanDriver.cs>,
  <https://www.naps2.com/sdk/doc/api/>. 64-bit apps need true 64-bit TWAIN drivers **[M]**
  <https://lists.freedesktop.org/archives/libreoffice-commits/2018-February/151139.html>.
- Rust: crate `twain` 0.1.0 (2021, Windows only, unmaintained) **[M]** <https://lib.rs/crates/twain>;
  realistically own FFI against `twain.h` in a separate 32-bit helper exe (`i686-pc-windows-msvc`)
  with a message loop **[L]**.
- Licence: ship `TWAINDSM.dll` unmodified as a separate file, add an LGPL notice **[M]**.
- Effort: 3 to 5 weeks **[L]**. Only worth it for scanners whose WIA driver lacks features
  (some fi-series/PaperStream settings, image processing in the driver) **[M]**.

---

## 5. Vendor-specific button protocols (notes)

- **Brother "Scan to PC" (brscan-skey)**: the PC registers itself by SNMP SET (community `internal`,
  OID `1.3.6.1.4.1.2435.2.3.9.2.11.1.1.0`) with a string like
  `TYPE=BR;BUTTON=SCAN;USER="name";FUNC=IMAGE;HOST=ip:54925;APPNUM=1;DURATION=360;`; `USER` is shown
  on the device LCD; button presses arrive as UDP packets on **54925**; image data can be fetched on
  TCP **54921** **[M]** (reverse-engineered, partly unclear)
  <https://brother-mfc.sourceforge.net/network.html>. MIT-licensed C implementation (archived 2024,
  tested on DCP-J105 and MFC-J430W) receives the image over the same connection **[H]**
  <https://github.com/darsto/brother-scanner-driver> (fork: `pietern/brother-scand`). GPL-3 Python
  alternative: <https://github.com/asmw/brother-scan> **[H]**. Combine with eSCL pull for the image
  on newer models **[L]**.
- **HP "Scan to Computer"**: register a destination via `/WalkupScanToComp/WalkupScanToCompDestinations`,
  then long-poll `/EventMgmt/EventTable`; MIT Node.js implementation `node-hp-scan-to` appears on the
  printer panel under its label and supports HP's protocol or eSCL for the image **[H]**
  <https://github.com/manuc66/node-hp-scan-to>; endpoint details from a capture **[M]**
  <https://gist.github.com/cullenmcdermott/9bc441298002660bb9182c4e1f7d559d>.
- **Epson**: button scans over the network need Epson Scan 2 (and Event Manager) running on the PC
  **[H]**
  <https://files.support.epson.com/docid/cpd5/cpd59609/source/scanners/source/troubleshooting/reference/problem_network_scanning_escan2.html>;
  Epson lists port 1865 and 3289 for scanning **[M]**; no public protocol write-up found **[M]**. ESC/I-2
  is implemented by SANE `epsonds` **[H]** <https://man.he.net/man5/sane-epsonds>.
- **Canon PIXMA/MF**: BJNP on port 8612 (MFNP 8610); SANE pixma exposes the scan button as polled
  options; newer models dropped BJNP, eSCL is the way there **[H]**
  <https://man.archlinux.org/man/sane-pixma.5.en>. No public "network push" spec found **[M]**.

---

## Recommended order

1. **Backend trait** in `lectoscan-net`/`lectoscan-app` (iX1600 becomes one backend). Small.
2. **eSCL client** (Rust, own code, escl-rs / stapelberg / go-mfp as references), Windows + Linux.
   Include ADF polling ("start when paper is inserted") as the button replacement and
   `ScannerAdfMultipickDetected` for double feeds. Test against go-mfp's simulator, NAPS2's eSCL server
   or AirSane, then one real MFP.
3. **WIA 2.0** (Windows): widest Windows reach, real button events; also covers WSD and Mopria eSCL
   devices the user installed in Windows.
4. **SANE via runtime-loaded libsane** in a helper process (Linux): widest Linux reach including
   sane-airscan (eSCL+WSD) and USB ScanSnaps.
5. **Brother button** add-on (SNMP + UDP 54925) on top of eSCL/SANE; then HP WalkupScanToComp.
6. **Native WSD** (Linux button via `ScanAvailableEvent`, WSD-only document scanners like ADS-2700W
   and ES-580W without SANE).
7. **TWAIN** only on concrete demand.

Optional later: a `saned` network client (reach Linux-shared scanners from Windows).

## Licence summary

| May use / port (keep notices) | Behaviour reference only, no code | Runtime only, separate |
|---|---|---|
| escl-rs (MIT/Apache), stapelberg/airscan (Apache-2.0), go-mfp (BSD-2), ipp-usb (BSD-2), darsto/brother-scanner-driver (MIT), node-hp-scan-to (MIT), NAPS2.Sdk.Samples (MIT), Microsoft Learn docs | NAPS2 app (GPL-2.0+), NAPS2.Sdk/Escl/Images (LGPL-2.1+), sane-airscan (GPL-2.0+), Simple Scan (GPL-3.0), gscan2pdf (GPL-3.0), wsd-scan / WSD-python (GPL-3.0), asmw/brother-scan (GPL-3.0), escl-scan crate (GPL-3.0) | system libsane (SANE exception), TWAINDSM.dll (LGPL), AirSane (GPL-3.0, separate service) |

Mopria eSCL spec: implement from it, but do not redistribute or quote it at length, and do not use the
Mopria name **[H]** <https://mopria.org/spec-download>.

## References

- Mopria specifications: <https://mopria.org/specifications>, licence: <https://mopria.org/spec-download>,
  Windows support: <https://mopria.org/scan-with-windows>
- ChromeOS Compatible Scanner spec: <https://developers.google.com/chromeos/peripherals/cc-scanner-v1>
- eSCL write-up: <https://writeups.csirt.muni.cz/content/blog/escl/>
- sane-airscan (README, compatibility table, LICENSE): <https://github.com/alexpevzner/sane-airscan>
- sane-escl: <https://manpages.debian.org/man/sane-escl>
- go-mfp: <https://github.com/OpenPrinting/go-mfp>; ipp-usb: <https://github.com/OpenPrinting/ipp-usb>
- escl-rs: <https://github.com/xJonathanLEI/escl-rs>; stapelberg/airscan: <https://github.com/stapelberg/airscan>
- NAPS2: <https://github.com/cyanfish/naps2>, SDK docs: <https://www.naps2.com/sdk/doc/api/>,
  driver enum: <https://www.naps2.com/sdk/doc/api/NAPS2.Scan.Driver.html>
- WS-Scan schema: <https://learn.microsoft.com/en-us/windows-hardware/drivers/image/scan-service--ws-scan--schema>,
  ScanAvailableEvent: <https://learn.microsoft.com/en-us/windows-hardware/drivers/image/scanavailableevent>,
  WIA with WSD: <https://learn.microsoft.com/en-us/windows-hardware/drivers/image/wia-with-web-services-for-devices>
- WS-Scan contribution to PWG: <https://news.microsoft.com/source/2008/05/29/microsoft-contributes-web-services-protocol-to-broaden-interoperability/>
- wsd-scan: <https://github.com/Tobag/wsd-scan>
- SANE licence: <https://gitlab.com/sane-project/backends/-/raw/master/LICENSE>, devices:
  <https://sane-project.gitlab.io/website/sane-backends.html>, net protocol:
  <https://sane-project.gitlab.io/standard/net.html>
- Simple Scan scanner thread: <https://github.com/GNOME/simple-scan/blob/master/src/scanner.vala>
- WIA events: <https://learn.microsoft.com/en-us/windows/win32/wia/-wia-wia-event-identifiers>,
  windows-rs ImageAcquisition: <https://microsoft.github.io/windows-docs-rs/doc/windows/Win32/Devices/ImageAcquisition/index.html>,
  ImageScanner: <https://learn.microsoft.com/en-us/uwp/api/windows.devices.scanners.imagescanner>
- TWAIN DSM: <https://github.com/twain/twain-dsm>
- Brother: <https://brother-mfc.sourceforge.net/network.html>, <https://github.com/darsto/brother-scanner-driver>
- HP: <https://github.com/manuc66/node-hp-scan-to>
- Canon pixma: <https://man.archlinux.org/man/sane-pixma.5.en>
- Windows Protected Print vs scanning: <https://openprinting.github.io/OpenPrinting-News-Windows-Protected-Print-vs.-Scanning-under-Windows>
