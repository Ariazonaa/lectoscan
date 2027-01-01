# ScanSnap over USB

The app, `lectoscan-service` and the `lectoscan` command can scan over a USB cable on Windows, Linux and macOS. Plug the scanner in and scan.
There is nothing to pair.

| Model | State |
|---|---|
| iX1600 | Tried on a real scanner |
| iX1500, iX1400, iX1300, iX500, iX100 | Should work, nobody has tried it yet |
| S1500 | Tried on real scanners, on Windows with the ScanSnap driver and with WinUSB |
| S500M | Tried on a real scanner, on Windows with the WinUSB driver |
| S1500M, S500, S510, S510M | Should work, nobody has tried it yet |

**On an iX1600, switch Wi-Fi off on the scanner.** It refuses to scan over USB while Wi-Fi is on. If Wi-Fi
is on and this computer is paired, Lectoscan scans over Wi-Fi.

The Scan button on the touch panel (iX1600, iX1500) works while the app or the service runs. The panel
shows the profiles that were put there over Wi-Fi, and the button uses the one chosen there if this
computer has it. Otherwise it uses the active profile. Changes to profiles do not reach the panel over USB,
and there is no page counter. A scanner that never had a profile keeps its button locked: scan from the
app, or set it up over Wi-Fi once. With an address set by hand (`--ip`), USB is not used.

## Windows

Windows fetches Fujitsu's small USB driver by itself when the scanner is plugged in for the first time
(this needs internet). ScanSnap Home is not needed. If it or ScanSnap Manager is installed, quit it before you
scan: the driver lets two programs talk to the scanner at once, and their commands would mix. ScanSnap Manager
starts with Windows and stays next to the clock. Lectoscan says so and has a button that quits it; or right-click
its icon there and choose **Exit**. Then switch the scanner off and on.

The old S models work with the driver of ScanSnap Manager. Without it, Windows 11 may find none. Then put WinUSB on the scanner with
[Zadig](https://zadig.akeo.ie/): choose the ScanSnap there, WinUSB, then **Install Driver**. ScanSnap Manager
does not find the scanner any more after that, until you remove the driver in the Device Manager.

## macOS

Tested with an iX1600 on macOS 27. It needs no driver. If the Mac asks whether the accessory may
connect, allow it. Quit ScanSnap Home or ScanSnap Manager first, they keep the scanner for themselves.

## Linux: access to the scanner

Linux lets only root use the scanner until a udev rule allows it. The `.deb` and `.rpm` install the rule.
Plug the scanner in again after the installation.

For the AppImage, the Flatpak, the service and Docker, install it yourself:

```
sudo cp packaging/linux/70-lectoscan-usb.rules /etc/udev/rules.d/
sudo udevadm control --reload
```

The rule gives the scanner to whoever is logged in at the computer. A service has nobody logged in: remove
the `#` in front of one of the two `OWNER` lines at the end of the file, the first for `lectoscan.service`,
the second for Docker. Then plug the scanner in again.

## Docker

Nobody has tried this with a real scanner yet. Add this to the service in `compose.yaml`:

```yaml
    volumes:
      - /dev/bus/usb:/dev/bus/usb
    device_cgroup_rules:
      - "c 189:* rmw"
```

`docker compose run --rm lectoscan check` says whether it sees the scanner.
