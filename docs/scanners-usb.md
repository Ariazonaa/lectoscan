# ScanSnap, fi and Ricoh scanners over USB: research notes

Research of 2026-12-13: can Lectoscan drive PFU/Fujitsu/Ricoh scanners over USB, which models, and what
it would take. Sources are listed at the end; every claim carries a certainty mark:

| Mark | Meaning |
|---|---|
| **[src]** | read in source code (sane-backends at commit `f00ba38f`, 2026-12-10, or an Apache/MIT project) |
| **[doc]** | official documentation, man page, vendor page or a project's own README/wiki |
| **[local]** | read in files that ScanSnap Home 4.1 installs (`C:\Program Files (x86)\PFU\ScanSnap\Home`); facts only, nothing copied |
| **[forum]** | bug report, mailing list, issue comment |
| **[guess]** | our own inference, not verified |

## State (2026-12-24)

- `crates/lectoscan-usb` has the USB connection and a scan with the classic command set (path B below):
  colour, both sides, 150 to 600 dpi, double feed detection. An iX1600 scanned with it under Linux
  (300 dpi, both sides, 3.7 s for one sheet; 600 dpi, both sides, 11 sheets in a row, 10 s each on a
  Raspberry Pi 5). The other models are untested. The app and
  the service use it on Linux (`docs/usb.md`); Windows is next.
- **Wi-Fi has to be off on the iX1600.** While it is on, the scanner takes every setting over USB but
  refuses to feed (sense 3/80/33), even with no computer connected over Wi-Fi.
- The touch panel locks its Scan button until a computer signs in: JSON documents in SEND DIAGNOSTIC
  `SETUP PROF INFO` (protocol description of panelbeater, iX1500; the iX1600 does the same). A press then
  shows in byte 4 bit 0 of the status for one answer. Byte 14 bit 5 is set at rest and means nothing here.
  MODE SELECT page 2C tells the panel where it is (06 ready, 04 scanning, 05 done), page 2F value 01 before a
  scan sets its sheet count to 0.
- The page length mode needs the overscan bits too, or a sheet that goes in askew loses 1 to 3 mm.
- Try it: `cargo run -p lectoscan-usb --example usb-scan` lists the scanner and moves no paper;
  with a folder name it scans the feeder into it.
- On Linux the user needs access to the device: `packaging/linux/70-lectoscan-usb.rules`. On Windows it
  works with the WinUSB driver only so far.
- ScanSnap Home's device layer for the iX100 to iX1600 holds the classic commands and not the ones it
  uses over Wi-Fi, and reaches the scanner through Windows' still image interface (STI) **[local]**. The
  layer for the iX2400 and iX2500 has the same set plus one unknown command (`F2`) **[local]**.

## Summary

- **Yes, realistic, for everything the SANE `fujitsu` backend drives.** These scanners speak one
  SCSI-like command set over USB, wrapped in a fixed 31-byte command / 13-byte status envelope. That
  covers the iX500, iX100, iX1300, iX1400, iX1500, iX1600, S1500, S500/S510 and almost all fi-5/6/7/8
  models. **[src]**
- **Our Wi-Fi code already speaks half of it.** INQUIRY, VPD page 0xF0, REQUEST SENSE, READ 0x28 (data
  types 0x00 image and 0x80 pixel size), GET HARDWARE STATUS 0xC2 and SCANNER CONTROL 0xF1 are the same
  commands with the same layouts. The sense codes (3/80/01 jam, 3/80/03 hopper empty) match too.
  Different: SANE scans with the classic set (SET WINDOW 0x24, MODE SELECT 0x15, OBJECT POSITION 0x31,
  SCAN 0x1B). ScanSnap Home over Wi-Fi uses the vendor set D5/D8/E9/D4/E0/D6. **[src]** vs our notes
- **Unknown:** does an iX1600 accept our Wi-Fi command sequence (D5 … D6) over USB? ScanSnap Home binds
  iX1400 and iX1600 to the iX1500 driver package **[local]**, so a single USB capture answers it. If it
  does, USB support for the iX1600 is mostly a new transport under the existing scan code.
- **Firmware-upload models (S300, S1300, S1300i, S1100, S1100i, fi-60F/65F):** possible but expensive.
  They use a different, Epson-derived chip and command set. The host must upload a copyrighted firmware
  file and calibrate raw sensor data. Low priority. **[src] [doc]**
- **SV600, iX2400, iX2500, SP series:** not realistic without captures. The SV600 uses a modified
  protocol **[forum]**. The iX2400 has a SANE entry but no confirmed working scan **[forum]**. The iX2500
  is in no open driver at all. The SP series is listed as unsupported by SANE **[doc]**.
- **Windows is the hard part, not the protocol.** The scanners use a vendor-specific USB interface
  (class 0xFF). libusb/`nusb` need WinUSB bound to the device. That replaces ScanSnap Home's driver
  (Zadig). The alternative is to talk through the driver ScanSnap Home already installs (an "Imaging
  device", very likely `usbscan.sys`) with plain `CreateFile`/`ReadFile`/`WriteFile`. Linux needs only a
  udev rule.

## 1. The USB protocol and how it relates to our Wi-Fi tunnel

### Envelope (SANE `fujitsu`, also used by scan2drive and s1500d)

| Phase | Endpoint | Bytes | Layout |
|---|---|---|---|
| Command | bulk OUT (0x02) | 31 | byte 0 = `0x43` ('C'), bytes 1..18 zero, CDB at offset 19 (0x13), zero padded |
| Data out (optional) | bulk OUT | as the CDB says | raw parameter data (window, mode page, LUT …) |
| Data in (optional) | bulk IN (0x81) | as requested | raw reply (INQUIRY data, image chunk …) |
| Status | bulk IN | 13 | byte 0 = `0x53` ('S'), byte 9 = SCSI status: 0 good, 2 CHECK CONDITION, 8 busy |

- Constants `USB_COMMAND_CODE 0x43`, `USB_COMMAND_LEN 0x1F`, `USB_COMMAND_OFFSET 0x13`,
  `USB_STATUS_CODE 0x53`, `USB_STATUS_LEN 0x0D`, `USB_STATUS_OFFSET 0x09`; 30 s timeouts. **[src]**
  (`backend/fujitsu-scsi.h`, `do_usb_cmd()` in `backend/fujitsu.c`)
- A short data-in phase plus CHECK CONDITION means "end of page". REQUEST SENSE then gives EOM/ILI and the
  residual in the information field, the same as on our Wi-Fi tunnel. **[src]**
- The CDB has room for 12 bytes (31 − 19). That is enough for the 12-byte READ our Wi-Fi client sends.
  **[src]** arithmetic. Whether the extra bytes 10..11 (image index, chunk) mean anything over USB:
  **[guess]**, see open questions.
- Sizes 31/13 match USB Mass Storage BOT (CBW/CSW), but the signatures are `C`/`S`, not `USBC`/`USBS`. It is
  not mass storage, so no OS storage driver claims it. **[src]** + **[guess]**
- USB descriptor of an iX2400: one interface, class/subclass/protocol `ff/ff/ff`, bulk EP 0x81 IN and 0x02
  OUT, 512-byte packets, USB 3 capable **[forum]** (sane issue 838). Same endpoints on the S1500 **[doc]**
  (s1500d).
- The status poll is only polled: there is no interrupt endpoint, so the scan button must be polled via
  0xC2, as on Wi-Fi **[doc]** (s1500d).

Compared to our Wi-Fi request body (`scsi.rs`: `u32 cdb_len, u32 in_len, u32 out_len, 4 zero, CDB[16],
out`): over USB the lengths are not sent. The host simply writes `out` and reads `in_len` bytes after the
command. A common `Transport` trait `scsi(cdb, out, in_len) -> ScsiReply { status, data }` fits both.
**[guess]** (design)

### Command sets side by side

| Function | Our Wi-Fi sequence (iX1600, ScanSnap Home) | SANE `fujitsu` over USB | Same? |
|---|---|---|---|
| Identify | `12` INQUIRY 0x60, `12 01 F0` VPD page 0xF0 | INQUIRY std (96 B) + EVPD page 0xF0 | yes **[src]** |
| Status / button | `C2`, byte 3 bit 7 hopper empty, byte 4 bit 0 scan button | GET_HW_STATUS 0xC2: `hopper` = !byte3.7, `scan_sw` = byte4.0, `wifi_sw/w_use/w_use2` = byte 16 bits 7..5 | yes; our "byte 16 = e0 while connected" are the three Wi-Fi bits **[src]**. Our panel request bit (byte 14 bit 5) is not named in SANE. |
| Scanner control | `F1 0F 01` | SCANNER_CONTROL 0xF1. Function = low nibble of byte 1 + byte 2 << 4, so `0F 01` = 0x1F = `SC_function_continuous` | same opcode; the name is **[src]**-derived, its effect **[guess]** |
| Reserve / release | `D5` (session, 8 B out/in), `D6` release | RESERVE UNIT 0x16 / RELEASE UNIT 0x17 (defined) | different opcodes |
| Window | `E9`, 32 B (dpi, width, height in 1/1200 inch) | SET WINDOW 0x24, 8 B header + 64 B descriptor per side (front 0x00, back 0x80) | different, same idea |
| Mode | `D4`, 80 B | MODE SELECT 0x15 pages (auto, double feed, background, dropout, buffering, prepick), SEND 0x2A (LUT, JPEG Q-table), SEND DIAGNOSTIC "SET PRE READMODE" (iX500 > 300 dpi) | different |
| Start / feed | `D8` start, `E0` feed sheet | OBJECT POSITION 0x31 (feed), SCAN 0x1B with window IDs | different |
| Image data | `28 00 00 02 00 <side> 30 00 00 00 <idx> <chunk>` | READ 0x28: byte 2 data type 0x00, byte 5 window ID 0x00/0x80, bytes 6..8 length | same command; our 0x300000 length and window byte fit SANE's layout **[src]** |
| Image info | `28 00 80 00 00 <side> 00 00 20` | READ data type 0x80 = pixel size, 0x20 B (`num_x, num_y, paper_w, paper_l`, flags) | identical **[src]** |
| Errors | `03` REQUEST SENSE: 3/80/01 jam, 3/80/03 feeder empty | sense_handler: 3/80/01 jam, 3/80/02 cover open, 3/80/03 hopper empty, 3/80/07 double feed, 3/80/20 stop button, 3/80/30 not enough paper, 3/80/33 "WiFi control error" … | identical; SANE's list gives us texts we have not seen yet **[src]** |
| Color | color only; gray made on the host | iX500: "Hardware only scans in color. Backend generates binary and grayscale modes" | consistent **[doc]** (`fujitsu.desc`) |

The D-commands (D4, D5, D6, D8, E0, E7, E9) do not appear anywhere in `fujitsu.c`/`fujitsu-scsi.h`
**[src]**. The scansnack iX500 Wi-Fi write-up shows the same D-sequence for the iX500 over Wi-Fi. It also
lists further read-only vendor queries: D9 counters, E7 firmware/serial, E6 power-off, EB battery save
**[doc]**. scan2drive's iX500 driver was "implemented from scratch based on USB traffic captures". It uses
only the classic set (MODE SELECT, SET WINDOW, SEND, F1, C2, 0x31, 0x1B, READ) **[src]**. So at least the
iX500 over USB was driven with the classic set by the Windows software of that time. Whether ScanSnap
Home 4.x does the same over USB on an iX1600, or uses the D-set as on Wi-Fi, is **unknown**.

## 2. Models

Columns: **USB ID** as `vendor:product` (0x04C5 = Fujitsu/PFU, 0x05CA = Ricoh). **SANE** = backend and
status from the `.desc` files (complete > good > basic > minimal > untested > unsupported). **FW** =
firmware upload needed. **Lectoscan path**: A = our Wi-Fi D-sequence over USB (needs a capture to confirm),
B = classic fi command set (as SANE), C = epjitsu-style (firmware + calibration), – = not realistic now.

### ScanSnap

| Model | USB ID | SANE | FW | Lectoscan path | Notes |
|---|---|---|---|---|---|
| iX1600 | 04c5:1632 **[src][doc][local]**; Ricoh-branded units 05ca:03cb **[local]** | fujitsu, good **[src]** | no | A or B; we own one | Works with SANE over USB **[forum]** (issue 435); validated in holgerkrupp/Scan on firmware 0V00 **[doc]**. Over USB fails with sense 3/80/33 "WiFi control error" while connected over Wi-Fi; worked with Wi-Fi off **[forum]** (issue 494). The 05ca:03cb ID is not in SANE's conf. ScanSnap Home binds it to the iX1500 driver package **[local]**. |
| iX1500 | 04c5:159f | fujitsu, good | no | A or B | Same driver package as iX1600 in ScanSnap Home **[local]**. Wi-Fi protocol documented by scansnack **[doc]**. |
| iX1400 | 04c5:1630; Ricoh 05ca:03ca **[local]** | fujitsu, untested **[src]**; a user reports "works well", proposes good **[forum]** (issue 786) | no | A or B | USB only (no Wi-Fi), so USB is the only way to support it. iX1500 driver package **[local]**. |
| iX1300 | 04c5:162c; Ricoh 05ca:03c9 **[local]** | fujitsu, good | no | B (A unknown) | Own driver package SSiX13 **[local]**. Users report detection after adding the ID, mixed success with frontends **[forum]** (issues 641, 692). |
| iX500 | 04c5:132b | fujitsu, good | no | B (reference: scan2drive, thde/ix500, both Apache-2.0) | Needs `need_diag_preread` above 300 dpi, Q-table, hopper check before OBJECT POSITION; lamp autodetect locks it up **[src]**. iX500EE 04c5:13f3 is treated the same, untested. |
| iX100 | 04c5:13f4; Ricoh 05ca:03c8 **[local]** | fujitsu, good | no | B | Battery model, simplex. Has gray/lineart in hardware, unlike the iX500 **[src]**. |
| iX2400 | 05ca:03e3 **[src][forum][local]** | fujitsu, untested; IDs added 2026-06-11 (commit 097d99b1) **[src]** | no **[guess]** | – until captured | Issue 838 (opened 2026-01-17) shows detection only, no scan report **[forum]**. |
| iX2500 | 05ca:031a **[local]**, also VueScan **[doc]** | not listed | ? | – until captured | No open-source driver known. Wi-Fi model, so the Wi-Fi route may be easier. |
| SV600 | 04c5:128e; Ricoh 05ca:03c7 **[local]** | fujitsu, unsupported: "Also has a second USB VID 0x13ba. Will require some gymnastics" **[src]** | ? | – | Overhead book scanner. "Modified version of the standard Fujitsu protocol … a few unknown commands, which we would have to parrot" (A. Noah, 2014) **[forum]**. |
| S1500 / S1500M | 04c5:11a2 | fujitsu, complete | no | B | Validated in holgerkrupp/Scan **[doc]**. s1500d documents its status bits **[doc]**. |
| S510 / S510M | 04c5:1155 / 04c5:116f | fujitsu, complete | no | B | |
| S500 / S500M | 04c5:10fe / 04c5:1135 | fujitsu, complete | no | B | |
| S1300i | 04c5:128d | epjitsu, good | yes, `1300i_0D12.nal` | C | Firmware is "a copyrighted work of Fujitsu, so cannot be provided" **[doc]** (man page). Always scans triplex color; software makes gray **[src]**. |
| S1300 | 04c5:11ed | epjitsu, good | yes, `1300_0C26.nal` | C | |
| S300 / S300M | 04c5:1156 / 04c5:117f | epjitsu, good | yes, `300_0C00.nal` / `300M_0C00.nal` | C | |
| S1100i | 04c5:1447 | epjitsu, good | yes, `1100i_0A00.nal` | C | Simplex, USB powered. |
| S1100 | 04c5:1200 | epjitsu, good | yes, `1100_0B00.nal` | C | |
| N1800, N7100 (network) | N7100 USB 04c5:146f | N1800 unsupported, N7100 untested | – | – | Network appliances. |
| fi-5110EOX(2/3/M) | 04c5:1096 / 10e6 / 10f2 | fujitsu, complete | no | B | Old ScanSnap-branded fi models; still in ScanSnap Home's device list **[local]**. |

### fi series (Fujitsu, later Ricoh-branded; all SANE `fujitsu`, no firmware upload)

| Family | USB IDs (04c5:…) | SANE status | Notes |
|---|---|---|---|
| fi-8150 / 8250 / 8170 / 8270 / 8190 / 8290, fi-8150U / 8250U | 1601 / 1602 / 15ff / 1600 / 15fd / 15fe, 162d / 162e | good | "Ethernet not supported" (USB only in SANE). Current models. |
| fi-8040 | 05ca:0307 | untested | Ricoh-only ID. |
| fi-800R | 15fc | good | Card return path supported. |
| fi-7300NX | 1575 | good | Ethernet/Wi-Fi not supported in SANE. |
| fi-7160 / 7260 / 7180 / 7280 | 132e / 132f / 132c / 132d | complete | |
| fi-7140 / 7240 / 7135 / 7235 / 7130 / 7230 / 7125 / 7225 / 7120 / 7220 | 14df / 14e0 / 14e1 / 14e2 / 14e3 / 14e4 / 14e5 / 14e6 / 14e7 / 14e8 | fi-7140 good, rest untested | |
| fi-7460 / 7480 | 14be / 14b8 | good | |
| fi-7600 / 7700 / 7700S | 1521 / 1520 / 1522 | good / good / untested | |
| fi-7800 / 7900 | 160b / 160a | good | Production scanners. |
| fi-7030 | 151f | good | |
| fi-400F | 151e | untested | |
| fi-6xxx (6110, 6130/6230/6140/6240 and Z/ZLA, 6670/6770/6750S, 6800, 6400/6420) | 11fc, 114f/1150/114d/114e, 11f1–11f4, 145f–146e, 1174–1178, 119d/119e, 14ac/14bd | mostly complete/good, ZLA and a few untested | Older; "won't wakeup via software" on 6670/6770. |
| fi-5xxx, fi-4xxx (USB variants) | 1097, 10e0, 10e1, 10e2, 114a, 10ad, 1095, 10e7, 1213, 1041/1042/10ae/10af, 10cf, 1078 | mostly complete | Legacy. |
| fi-60F / fi-65F / fi-70F (A6 flatbeds) | 10c7 / 11bd / Ricoh 05ca:0308 | epjitsu, good / good / untested | Firmware upload; fi-70F moved from fujitsu to epjitsu on 2026-06-11 **[src]** (commit 7c4acc98). |

All IDs and statuses in both tables: `backend/fujitsu.conf.in`, `backend/epjitsu.conf.in`,
`doc/descriptions/fujitsu.desc`, `doc/descriptions/epjitsu.desc` **[src]**, unless marked otherwise.

### SP series and others

- **SP-2x/3x (ScanPartner, USB) are listed as NOT working** with the fujitsu backend. ScanPartner SP30
  (04c5:140a) is "good" with the remark "questionable because other SP scanners are unsupported" **[src]
  [doc]**.
- SP-1120/1125/1130 (and N variants) are not in SANE. PFU ships a proprietary SANE-based "Image Scanner
  Driver for Linux" for SP and fi models **[doc]**. Their protocol is unknown to us; a different chipset
  is **[guess]**.
- PFU's official Linux driver exists for fi/SP, not for ScanSnap **[doc]**.

## 3. Transport

### Linux

- Kernel: no driver claims a class-0xFF interface, so the device is free for user space. Access is
  through usbfs `/dev/bus/usb/BBB/DDD` **[doc]** (nusb docs, thde/ix500 README).
- Permissions: a udev rule per ID, e.g.
  `SUBSYSTEM=="usb", ATTRS{idVendor}=="04c5", ATTRS{idProduct}=="1632", MODE="0660", TAG+="uaccess"`.
  Ship one rules file listing all IDs we support in the .deb/.rpm; for the AppImage, document it.
  thde/ix500 and sane issue 435 use the same pattern with `GROUP="scanner"` **[doc][forum]**.
  Distributions with SANE installed often already grant access to known scanner IDs **[guess]**: verify
  per distro.
- Conflicts: if a SANE frontend, `saned` or `scanbd` holds the device, claiming the interface fails (EBUSY).
  Report that clearly instead of retrying **[guess]**.

### Windows

The device needs a driver bound before any user-mode program can open it. Options:

| Option | How | Coexists with ScanSnap Home? | Notes |
|---|---|---|---|
| 1. Use ScanSnap Home's driver | Device shows as an "Imaging device" with ScanSnap Home installed **[doc]** (PFU FAQ). If that is `usbscan.sys`, open it with SetupAPI (image device interface) + `CreateFile`; bulk endpoints are plain `WriteFile`/`ReadFile`; `IOCTL_GET_PIPE_CONFIGURATION` lists the pipes. The kernel driver adds no protocol of its own **[doc]** (Microsoft Learn). | yes (not at the same time; ScanSnap Home must be quit) | Best UX for people who have ScanSnap Home installed. That the driver is `usbscan.sys` is a **[guess]**: per-model user-mode DLLs (`SSiX1500-x64.dll`) next to INFs in `SSDriver\SSMini`, WIA helper programs and the Imaging class all point to the standard STI design **[local]**. The INF was not on this machine (no USB scanner was ever connected); check it on a machine that has one. Rust: `windows` crate, no libusb. |
| 2. WinUSB + `nusb` (or `rusb`) | Replace the driver with WinUSB via Zadig/libwdi. nusb: "your device or interface must be associated with the WinUSB driver" **[doc]**. libusb on Windows supports WinUSB, libusbK, libusb-win32 **[doc]**. | no: ScanSnap Home loses the USB scanner until the driver is rolled back in Device Manager | Needed for users without ScanSnap Home (the device then has no driver at all). Same code path as Linux. Zadig installs a self-signed catalog **[doc]** (libusb wiki). |
| 3. Own INF binding the inbox `usbscan.sys` | INF with our ID list, `Include=sti.inf` style | yes, as option 1 | Gives option 1 without ScanSnap Home. Needs a signed catalog or an admin accepting the unsigned-driver warning **[guess]**. Try only if options 1/2 are not enough. |
| 4. UsbDk (libusb backend) | Filter driver that detaches devices on demand | partly | Extra driver install for the user **[guess]**. Not recommended. |
| 5. WIA / TWAIN | – | – | ScanSnap: "does not support TWAIN drivers or ISIS drivers. ScanSnap Home must be installed as the driver" **[doc]** (PFU FAQ); no WIA scanning driver found **[forum]**. fi series: PaperStream IP (TWAIN/ISIS) and a WIA driver exist **[doc]**. A generic WIA backend would help fi users and other brands, but it is a separate feature and gives no low-level control. |

**Recommendation [guess]:** implement one USB transport over `nusb` (Linux, plus Windows with WinUSB),
plus a small Windows-only `usbscan` transport (option 1). At start, Lectoscan enumerates: an Imaging device
with a known ID → option 1; a WinUSB device → nusb; a known ID without a driver → offer a guided WinUSB
install, never automatic. On every platform, refuse to scan while ScanSnap Home runs, as today for Wi-Fi.

`nusb` (0.2.9, pure Rust, async or blocking, hotplug on all platforms) fits better than `rusb`. It needs
no C libusb to bundle, and Tauri builds stay simple **[doc]**. Bulk IN request sizes should be multiples
of 512 to avoid overflow errors **[guess]** (general USB rule).

## 4. Licensing

- sane-backends `fujitsu.c`/`epjitsu.c`: **GPL-2.0-or-later with the SANE exception**. The exception only
  covers *linking* a SANE library into an executable. It does not allow copying backend code into an
  MIT/Apache program **[src]** (file headers, `LICENSE`). So: **no code, no tables, no macro lists
  copied.**
- What we may use: facts needed for interoperability. Opcodes, byte offsets, bit meanings, USB IDs,
  sense codes, the envelope layout, the order of commands. We write them down in our own words and
  tables (as this file does) and write our own code. Note where a fact came from, as in
  `ix1600-notes.md`. Facts are generally not protected by copyright; the expression is **[guess]**
  (not legal advice).
- The SANE *standard* (API, network protocol) is public domain **[doc]** (`LICENSE`). Loading a system
  `libsane` at runtime on Linux, to offer all SANE scanners as an extra backend, is allowed by the
  exception, as long as only SANE's API is used **[src]** + **[guess]**. That would be a separate feature.
- Apache-2.0 references: stapelberg/scan2drive (`internal/fss500`) and thde/ix500 **[doc]**. Their code
  could be ported with attribution. Copied parts would then be Apache-2.0 only and need NOTICE handling
  in our MIT OR Apache-2.0 repo. Use them as references, as with scansnack **[guess]**.
- MIT references: holgerkrupp/Scan (macOS, libusb, native Fujitsu) **[doc]**, scansnack (Wi-Fi).
- epjitsu firmware (`.nal`) belongs to PFU and must not be shipped. Users would have to point Lectoscan
  at their own copy, as SANE requires **[doc]**.
- Do not copy ScanSnap Home files or their contents into the repo. The model/ID table above uses only
  facts from `RepairDevice.id` **[local]**.

## 5. Plan and effort (all estimates **[guess]**, one developer)

1. **USB transport** (envelope, nusb backend, Linux udev, Windows usbscan + WinUSB detection, busy
   handling): 3–5 days.
2. **iX1600 over USB, path A** (only if the capture shows the D-set over USB, or a live test accepts
   it): 1–2 days on top of 1. The scan logic, image handling and sense texts exist already.
3. **Classic fi command set, path B** (INQUIRY/VPD parsing for capabilities, SET WINDOW, MODE SELECT
   pages, SEND LUT/Q-table, OBJECT POSITION, SCAN, READ, GHS, sense) for one model end to end:
   1.5–2 weeks. Each further model then takes 0.5–2 days of quirks with an owner testing builds. SANE's
   per-model overrides list which quirks exist (iX500 preread, Q-table, hopper check, …) **[src]**.
   Path B also opens iX500/iX100/iX1300/S1500/fi-7/fi-8 users.
4. **Ricoh-ID variants** (05ca:03c7–03cb): ID table entry plus one confirmation each.
5. **epjitsu family (path C):** 3–4 weeks: firmware upload, raw line data, coarse/fine calibration, color
   assembly. Only if owners ask for it.
6. **iX2400/iX2500/SV600:** start only from captures. Effort unknown.

Suggested order: 1 → capture on our iX1600 → 2 (or 3 with the iX1600 as first model) → 4 → 3 for other
models as owners show up.

## 6. What a model owner needs to provide

1. Model, firmware version (ScanSnap Home shows it), and the USB IDs. Windows: Device Manager →
   Details → Hardware IDs. Linux: `lsusb -v -d 04c5:` (or `05ca:`).
2. **A USB capture of ScanSnap Home** on Windows with Wireshark + USBPcap (USBPcap comes with the
   Wireshark installer as an option) **[doc]**:
   - Close ScanSnap Home. Start Wireshark, pick the USBPcap root hub the scanner is on, start capturing.
     Then plug in or power on the scanner and start ScanSnap Home, so enumeration and initialization
     are recorded.
   - Scan **one blank or test page** (no private documents) with: color 300 dpi duplex; then 150 and
     600 dpi; gray; black-and-white; simplex; a fixed paper size (A4); then press the scanner's Scan
     button once; start a scan with an empty feeder; provoke a jam if possible.
   - Write down the time and action of each step, save as `.pcapng`, send privately. Captures contain the
     scanned images and the serial number (as for Wi-Fi, see `ix1600-notes.md`).
3. Alternatively or additionally, on Linux: `SANE_DEBUG_FUJITSU=35 scanimage -d fujitsu … > /dev/null
   2> log.txt`. This shows the classic command set working on that model (debug level 30/31 dumps the
   bytes) **[src]**.
4. Willingness to run test builds: one scan per setting, plus button and error cases.

## 7. Open questions

1. Does ScanSnap Home 4.x drive an iX1600 over USB with the D-set (as over Wi-Fi) or with the classic
   set? Its files point to the classic set **[local]**; a capture would prove it (step 6.2).
2. Is ScanSnap Home's kernel driver `usbscan.sys`? Check `SSiX1500-x64.inf` on a machine where the
   scanner was connected over USB, or Device Manager → Driver details.
3. Answered: the iX1600 refuses USB scans while its Wi-Fi is on, and switching it off is enough.
4. Do the classic commands also work through the Wi-Fi tunnel? Then one command layer could serve both
   transports **[guess]**.
5. Do Ricoh-branded units (05ca:03cb etc.) behave exactly like the 04c5 ones? ScanSnap Home uses
   separate `…rh` INF files for them **[local]**.

## References

- sane-backends repository (commit `f00ba38f`, 2026-12-10): <https://gitlab.com/sane-project/backends>
  - `backend/fujitsu.c`, `backend/fujitsu-scsi.h`, `backend/fujitsu.conf.in`:
    <https://gitlab.com/sane-project/backends/-/tree/master/backend>
  - `backend/epjitsu.c`, `backend/epjitsu.conf.in`
  - `doc/descriptions/fujitsu.desc`, `doc/descriptions/epjitsu.desc`, `doc/sane-fujitsu.man`,
    `doc/sane-epjitsu.man`, `LICENSE`
  - Commits: iX2400 IDs <https://gitlab.com/sane-project/backends/-/commit/097d99b1ba>,
    fi-70F to epjitsu <https://gitlab.com/sane-project/backends/-/commit/7c4acc980b>,
    iX1400 <https://gitlab.com/sane-project/backends/-/commit/9144eada44>
- Supported device list: <http://www.sane-project.org/sane-supported-devices.html>
- Man pages online: <https://man.archlinux.org/man/sane-fujitsu.5.en>,
  <https://man.archlinux.org/man/sane-epjitsu.5.en>
- SANE issues: iX1600 USB works <https://gitlab.com/sane-project/backends/-/issues/435>; iX1600 Wi-Fi
  conflict <https://gitlab.com/sane-project/backends/-/issues/494>; iX1400
  <https://gitlab.com/sane-project/backends/-/issues/555>,
  <https://gitlab.com/sane-project/backends/-/issues/786>; iX1300
  <https://gitlab.com/sane-project/backends/-/issues/641>,
  <https://gitlab.com/sane-project/backends/-/issues/692>; iX2400
  <https://gitlab.com/sane-project/backends/-/issues/838>; SV600
  <https://gitlab.com/sane-project/backends/-/issues/89>
- SV600 protocol remark (sane-devel, 2014):
  <https://alioth-lists.debian.net/pipermail/sane-devel/2014-July/032495.html>
- stapelberg/scan2drive, iX500 USB driver from captures (Apache-2.0):
  <https://github.com/stapelberg/scan2drive/tree/main/internal/fss500>
- thde/ix500, Go iX500 driver over usbfs (Apache-2.0): <https://github.com/thde/ix500>
- s1500d, S1500 USB protocol notes: <https://mmacpherson.github.io/s1500d/protocol>
- holgerkrupp/Scan wiki, macOS app with native Fujitsu USB (MIT): <https://github.com/holgerkrupp/Scan/wiki>
- scansnack (MIT), iX500/iX1500 Wi-Fi protocol and model list: <https://github.com/elte0/scansnack>
  (`docs/protocol-ix500.md`, `docs/models.md`)
- VueScan model pages (USB IDs): <https://www.hamrick.com/vuescan/fujitsu_scansnap_ix1600.html>,
  <https://www.hamrick.com/vuescan/ricoh_scansnap_ix2500.html>
- PFU FAQ, no TWAIN/ISIS for ScanSnap:
  <https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/27610858674713-Does-the-ScanSnap-Series-support-TWAIN-or-ISIS>
- PFU fi-8170 (WIA driver, PaperStream IP): <https://www.pfu.ricoh.com/global/scanners/fi/fi8170/>
- PFU Image Scanner Driver for Linux (fi/SP): <https://www.pfu.ricoh.com/global/scanners/fi/dl/ubuntu-fi-7x60.html>
- Microsoft, usbscan.sys bulk access: <https://learn.microsoft.com/en-us/windows-hardware/drivers/image/usb-driver>,
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/image/accessing-kernel-mode-drivers-for-still-image-devices>
- nusb: <https://docs.rs/nusb/latest/nusb/>; libusb on Windows: <https://github.com/libusb/libusb/wiki/Windows>
- USBPcap: <https://desowin.org/usbpcap/>
