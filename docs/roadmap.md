# Lectoscan roadmap

What Lectoscan is for, what it can do by now and what comes next. Nothing here has a date. Wishes and
bugs: [issues](https://github.com/Ariazonaa/lectoscan/issues). What changed in each version:
[changelog](../CHANGELOG.md).

## What it is for

Press the button on the scanner and get a searchable, straight, well-named PDF where you want it. No account, no
cloud, no library in the background. On Windows, macOS, Linux, a Raspberry Pi or a NAS.

ScanSnaps come first. Scanners of other makers work too, as far as they speak an open protocol or Linux has a driver.

## Principles

1. **Local only.** Scans and text leave your computer only for the destinations you choose. No telemetry.
2. **Plain files.** PDFs in folders. No database to move or lose.
3. **No page gets lost.** What cannot be delivered is kept and sent later. Errors say what to do.
4. **Never cut into content.** Cropping, turning and dropping blank pages leave a page alone when unsure, and you
   can undo them.
5. **Updates break nothing.** Settings and pairing carry over, and updates are signed.
6. **Say what was tried.** The [model list](https://lectoscan.com/models.html) tells which scanners somebody has
   really used.
7. **Open and clean.** MIT or Apache-2.0. Facts from other projects, never their GPL code.

## Done

- **ScanSnaps over Wi-Fi:** iX1600, iX1500, iX2500, iX1300, iX500 and iX100, each tried on a real one. The iX110 is
  built but nobody has tried it.
- **ScanSnaps over USB:** iX1600, S1500 and S500M tried, more should work ([usb.md](usb.md)).
- **Other makers:** network scanners with AirScan (eSCL) on every system, SANE on Linux.
- **Without a window:** a service for Raspberry Pi, NAS and Docker with a web interface, Home Assistant over MQTT, a
  local API and notifications on your phone.
- **Destinations:** folders, Paperless-ngx, WebDAV and Nextcloud, S3, several at once. The iX1600 and the iX2500 can
  also save to a shared folder with no computer running.
- **For other devices:** phones and computers scan through Lectoscan with AirScan.
- **Documents:** text recognition on your computer, names from the content, splitting a stack, PDF/A or a password,
  small files, receipts as CSV, business cards as vCard.
- **Pages:** crop, straighten, clean, punch holes, blank pages, carrier sheets, editing before saving.
- **Five languages:** English, German, French, Spanish and Italian.

## Next

- **Other makers on Windows** through their drivers (WIA), also over USB.
- **Epson scanners in the network** with their Scan button, for models without AirScan. Needs somebody with one to
  try it.
- **iX2500:** your profiles and the progress on its display.
- **iX1500:** go on with the same stack after a jam or a double feed.
- **S1500 and S500 on Windows:** set up the driver from the app, without an extra tool.

## Later

- Folded A3 and long documents as one page.
- Settings of the scanner itself: power off, rollers, firmware. Needs recordings of what ScanSnap Home sends.
- Importing ScanSnap Home profiles on the Mac.
- An app for iOS and Android.
- fi-series, S1300i and other older ScanSnaps.
- Signed installers for Windows and macOS. Until then the [install guide](install.md) explains the warnings.

## Version 1.0

Three months without a serious bug, and a pass with a real screen reader.

## Not planned

A document library with sync, an account or a cloud service of our own, conversion to Office files.

## Background

- [Comparison with ScanSnap Home](scansnap-home-features.md)
- Scanners and protocols: [ScanSnaps over Wi-Fi](scanners-scansnap-wifi.md), [USB](scanners-usb.md),
  [other makers](scanners-other-brands.md)
