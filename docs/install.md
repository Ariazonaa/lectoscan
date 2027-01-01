# Installing Lectoscan

The files are on the [Releases](https://github.com/Ariazonaa/lectoscan/releases/latest) page. Those called
`command-line-tool-…` are for scripts, they are not the app.

## Windows

`Lectoscan_<version>_x64-setup.exe` installs for your user, no admin rights needed.

### "Windows protected your PC"

The installer isn't signed with a paid certificate yet, so Windows SmartScreen may warn you. Click
**More info**, then **Run anyway**. Every installer is built on GitHub from this repository, and
updates are signed: Lectoscan won't install an update whose signature doesn't match.

## macOS

`Lectoscan_<version>_universal.dmg` runs on Apple Silicon and Intel, from macOS 12. It scans over Wi-Fi or a [USB cable](usb.md).
Text recognition is built into macOS.

### "Lectoscan" Not Opened on a Mac

The Mac app isn't notarized by Apple yet, so macOS blocks it the first time and offers to move it
to the Bin. Click **Done** instead. Drag it into Applications and start it once. Then open **System Settings > Privacy & Security** and click
**Open Anyway**. On macOS 14 and older you can also right-click the app and choose **Open**.

When macOS asks whether Lectoscan may find devices on your local network, click **Allow**.
Without it Lectoscan can't reach the scanner and says so. You can change it later under
**System Settings > Privacy & Security > Local Network**.

## Linux

The [Flatpak](advanced.md#flatpak-linux) brings everything along. Otherwise text recognition needs
Tesseract, and adding pages from PDF files needs Poppler. The `.deb` and `.rpm` install both for you. On Arch:

```
pacman -S tesseract tesseract-data-deu tesseract-data-eng poppler
```

Without Tesseract the pages aren't turned upright and the PDFs can't be searched. ScanSnap Home, Wine or a Windows
VM are not needed.

## Scanners without a touch panel

- **iX1300**: set it up once with ScanSnap Home, quit ScanSnap Home, then click **Pair with the
  scanner**. Lectoscan uses the computer entry ScanSnap Home left on the scanner and doesn't change
  anything on it.
- **iX500, iX100, iX110**: quit ScanSnap Home and click **Pair with the scanner**. Lectoscan logs
  in with the scanner's Wi-Fi password. If you never changed it, that's the last four digits of
  the serial number and you won't be asked.

## The scanner is not found

The scanner and the computer have to be in the same network. A firewall in between must let UDP 52217 (finding
the scanner) and TCP 53218 and 53219 (scanning) through.

## Back to ScanSnap Home

Quit Lectoscan. On a scanner with a touch panel, pick your old user there.
