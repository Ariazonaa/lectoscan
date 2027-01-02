# Changelog

Newest version first. The release workflow takes a version's section (`## <version>`) as the
release notes, which the app also shows in its update note.

## 0.13.0

### New
- iX2500: the scanner can save to a shared folder by itself, as the iX1600 can (Settings > Scanner, or `lectoscan panel write --folder`). See [docs/advanced.md](https://github.com/Ariazonaa/lectoscan/blob/main/docs/advanced.md#saving-without-a-computer-ix1600).
- Notifications on your phone through ntfy, Pushover, Gotify, Telegram or Discord when a scan fails or a document does not arrive, if you like also for every saved document. Off until you set it up (Settings > Automation, in the web interface under Settings).
- Web interface: choose which profile the Scan button uses. That matters for the iX1500 and all models without a display, which do not say what was chosen on them (#18).

### Better
- A part of a town such as "Montréal - Zone 1" is no longer taken for the sender (#13).
- Linux, Raspberry Pi and Docker: several pages are prepared at the same time, as far as the memory allows. On four cores a stack is ready in about half the time or less (#18).

### Fixed
- iX1500: pairing after the scanner was reset. Its display offered "Lectoscan" only once it had a profile, and Lectoscan sent one only once it was chosen (#19).
- `{nr}` in file names counts on when a profile has no folder and only sends to Paperless-ngx, WebDAV or S3. Before, every document got number 1 (#18).

## 0.12.0

### New
- A scan can be cancelled, in the app and in the web interface. Over Wi-Fi a ScanSnap pulls its stack through by itself: what is already running is read to the end, so no page gets lost.
- Profiles that send by e-mail can name the recipients. The message is only opened, you send it.
- iX100 and iX110: pressing the Scan button again finishes the scan, and so does "Finish" in the app and in the web interface. There are now 30 seconds instead of 10 to put in the next sheet (#15, #16).
- USB on Windows: a button quits ScanSnap Manager or ScanSnap Home when it gets in the way.

### Fixed
- Windows, "Send by e-mail": Outlook is also used when it is chosen in Windows' settings but another program is still registered from before (#13). A mail program that is gone is no longer asked, also for several files.
- "After saving": an error that came very fast was not shown.

## 0.11.4

### Fixed
- Cropping on a dark background: also when a wide shadow lies above the page (#13).
- A post code or another short code is no longer taken for the sender.
- Windows, "Send by e-mail": with Outlook the new message is opened by Outlook itself. Before, some only showed "Either there is no default mail client …" (#13).

## 0.11.3

### Better
- USB on Windows: when ScanSnap Manager or ScanSnap Home is running, Lectoscan says so before and during the scan, not only after it has failed.

### Fixed
- Cropping and straightening on a dark background: also for a page that lies so far askew that it runs out of the scan, or whose edge is wavy (#13).

## 0.11.2

### Better
- Windows: the command line tool opened with a double click says where the app is, instead of closing at once.
- The command line tool is now called `command-line-tool-…` among the downloads, before `lectoscan-cli-…`. It was often taken for the app.
- USB on Windows: when the scanner does not answer and ScanSnap Manager or ScanSnap Home is running, the message says so. Connecting gives up after about half a minute instead of several.
- Cropping and straightening also work on a grey, black or coloured background, such as the S1500's. Before, the page stayed as scanned there.
- Lists full of numbers and codes are turned upright more often.

### Fixed
- USB on Windows with the scanner's own driver (seen with an S1500): a scan could stop with "protocol error: … bytes instead of …", and nothing went on after that (#13). A scan that breaks off now lets go of the sheet, and Lectoscan no longer hangs when the driver does.
- USB: a scanner that is busy for a moment is waited for instead of ending the scan with an error.
- USB: the iX500EE is recognised as an iX500. Not tried on a real one yet.

## 0.11.1

### Better
- Report a problem: also by email, without a GitHub account (lectoscan.com/report.html).
- Profiles that print after saving: the next stack can be scanned while the last one is saved. Lectoscan asks once for all stacks whether to print them; before, the question was lost when the next scan began.
- After a crash or a power cut, joined pages come back joined.
- A new installation starts light or black like the system. Yours keeps its look.
- When Lectoscan cannot start it says why instead of just being gone. On Windows the log also tells of a crash in a driver or library.
- Service with an iX1600: the scanner is left alone after two minutes, so its display can go off. Not with the API or MQTT on, and in Docker only with the host's network.

### Fixed
- Windows: on some computers Lectoscan ended right after the start, because of how one of the USB devices plugged in answers (#13).
- Service: a scan asked for by Home Assistant while the service stops is no longer cut off. It is saved whole, or refused.

## 0.11.0

### New
- Network scanners and multifunction printers of other makers (Canon, Epson, HP, Brother and others) with AirScan, without a driver, on every system: Settings > Other scanners. Tried with simulators only, not with a real one yet. Glass and feeder work, also the backs of a stack on a feeder for one side. Their Scan button does not.
- Web interface: save diagnostics for a bug report, below the log. For scanners of other makers they also say what the scanner can do.

### Better
- After a crash or a power cut, unsaved pages come back as you left them: in your order, turned, cut and with pages added from files. Joined pages come back as two.
- Linux, scanners of other makers: a SANE driver that crashes or hangs no longer takes Lectoscan with it.

### Fixed
- PDF with a password: characters like "²" or "½" in it also open the file in programs that write them another way (as "2").

## 0.10.1

### Better
- iX1600: the app leaves the scanner alone after two minutes, so its display can go off. The Scan button works as before. Not while a profile scans as soon as paper is in, or with the local interface or MQTT switched on.
- Linux packages: software centres show a description and a picture of Lectoscan.
- AppImage: AppImageUpdate and similar tools can update it.

### Fixed
- A power cut while settings are saved no longer loses the profiles.
- AirScan: a page whose transfer to the phone broke off was missing there. It is sent again now.
- Linux: the page scanned last is kept after a power cut too.
- Linux: closes two holes in a library (zbus): another program could cut Lectoscan off from the desktop or use up its memory.
- A file name that is too long is shortened, before the document could not be saved.
- Linux, scanners of other makers: feeders named "Simplex" are used.
- File name: the word "Betreff" is no longer part of the subject, and an appointment with a weekday is no longer taken for the date of the letter.
- iX1500: setting it up works after ScanSnap Home has written its profiles to the scanner. The profiles that are there stay. Not tested with Lectoscan on a real iX1500 yet.
- iX1500: short sheets, cards and receipts are cut out when the scanner fills the rest of the scan with grey. Not tested on a real iX1500 yet.

## 0.10.0

### New
- Your own script after saving: the service starts it with `--after-save`, and on Windows the app's "Open with" takes PowerShell scripts too.
- Web interface: choose several documents, download them as one ZIP or delete them.
- App: "Delete" under "Recently saved" moves a document to the recycle bin.
- With several ScanSnaps you choose which one is used (Settings > Scanner).
- A stack can be split without separator sheets: "By itself, from the text" starts a new document at page 1 or a new letterhead. All ways of splitting are in the web interface too.

### Fixed
- Back sides with nothing but pale grey print, such as small print, are no longer left out as blank.
- A stack scanned while a window still saves the one before is no longer lost or shown as saved: its pages stay until you save them.
- "Quit" discards only the pages it asked about, and waits for scans from Home Assistant and scripts. So does stopping the service.
- After a crash in the middle of a split stack, the documents already saved are not saved again.
- Service: with a full disk the pages stay in memory and are tried again.

## 0.9.0

### New
- Scanned pages survive a crash or a power cut: every page is on the disk as soon as it arrives, until it is saved or discarded. The app offers them again at the next start, the service saves them by itself and says so in the web interface. If the scan was cut short, both tell you that sheets may be missing.
- When Paperless-ngx, WebDAV, S3 or a folder on the NAS cannot be reached, Lectoscan keeps the finished file and sends it again by itself, also after a restart. What waits is listed under Recently saved and in the web interface, where you can try at once or discard it.
- Scan the next stack while the last one is still being read and saved: with "save right away" in the app, and in the service. Up to two more scans wait, they are saved in the order they were scanned.
- Press Scan again while pages still arrive (iX1500, iX1300, iX500, iX100, iX110), or while a document is being saved (scanner on USB): the next stack is scanned as soon as the scanner is free. Without paper in the feeder nothing happens.
- Split at separator sheets: the usual sheets of other programs work too, with a PATCHT barcode (as for Paperless-ngx) or the Patch T bars. Pages with real content are kept, also when such a barcode is on them.

### Better
- Web interface: when the browser translates the page, the name Lectoscan stays as it is.
- Clearer French, Spanish and Italian texts.

### Fixed
- Linux: the AppImage starts on Ubuntu 22.04 and other systems of that age too.
- iX1500: a double feed is noticed. The scan stops and says so, the pages read so far stay. Not tested on a real iX1500 yet.
- Service on Linux: when the NAS does not answer, the log says so instead of "File exists".

## 0.8.0

### New
- Make a finished PDF searchable, from any program: in the app under Recently saved, in the web interface on the scan page (choose a file or drop it there). The original stays as it is, the text goes into a new file. So far only the API could do it.
- ScanSnap S1500, S510 and S500 (also the M models) over USB. Tested by a user on an S1500 and an S500M: scanning from the app, the Scan button and both sides.
- macOS: scanning over a USB cable, without a driver. Tested on an iX1600: scanning from the app, the Scan button, and plugging the cable back in.
- Windows: a ScanSnap on USB also works with the WinUSB driver, for scanners Windows has no driver for.

### Fixed
- iX2500: Lectoscan did not show its firmware version. A user has now tested this model: pairing, scanning, the Scan button and both sides work.

## 0.7.0

### New
- Web interface: check the pages before saving. Turn them, leave some out, change their order, scan more pages and choose a name.
- Web interface: set up Paperless-ngx, Nextcloud (WebDAV) and S3 for a profile in the browser, with a connection check.
- Text recognition: a page in another language is read again in its own, if that language is installed (and among the chosen ones, if you chose some). Good for stacks with letters in several languages.
- macOS and Linux: the pages of a PDF file can be added to a scan, as on Windows. Linux needs Poppler for it (`poppler-utils`), which the `.deb` and `.rpm` install.
- The app and the web interface in French, Spanish and Italian. No native speaker has checked the translations yet, corrections are welcome. File names from the document (sender, type, amount) still work best with German and English papers.
- Linux: scanners of other makers work through SANE, over USB and in the network. Choose one under Settings > Scanner > Other scanners. Start the scan in the app, their own Scan button does not work, and pages are not cut to the paper automatically. The service has `--sane` for it. Tested only with simulated scanners so far, so please report how yours does.
- Linux: a Flatpak, for Fedora Silverblue, the Steam Deck and other systems where the packages do not fit. Text recognition and Poppler are inside. It does not update itself and cannot print, and nobody has tried it with a real scanner yet.
- Carrier sheets (the clear pocket for receipts and torn papers): Lectoscan recognises the sheet by its row of black squares and cuts out only the receipt, straight. Several receipts in one sheet stay together on one page.
- macOS: a notification after saving when no Lectoscan window is open. A click opens the file.
- Web interface: light colours when the system is set to light, and the arrow keys turn the pages of an open document.
- `lectoscan completions` prints a script that completes its commands with the Tab key.
- Local API: `POST /api/v1/ocr` takes a scanned PDF and gives it back searchable. The pictures stay untouched.

### Fixed
- Cropping: next to white paper no strip of the background stays any more where it gets lighter towards the side, and next to blue or grey paper only a narrow one.
- Cropping: at a wavy paper edge less of the shadow line stays, and a narrow strip of the paper's edge no longer gets painted over where it sticks out.
- Linux: the tray icon can be seen on light panels too.
- With a profile open over scanned pages, the Delete key no longer removes a page behind it. Tab stays in the open dialog, and Escape closes it from anywhere.

## 0.6.0

### New
- Service and Docker: a web interface on port 8766. Pair the scanner, scan, look at and download recent scans, and change profiles and settings in the browser, also on a phone. A new container needs no imported settings any more. The page works on the local network only and has a password, which you choose with a code from the log. The Docker image has it on (`LECTOSCAN_WEB=off` switches it off); without Docker set `LECTOSCAN_WEB=on`.
- Profiles can save to S3 storage: Amazon S3, MinIO, Garage, Cloudflare R2 and other services with the same interface. Add it under the profile's destinations. An existing file is never replaced, and when uploading fails the file goes to your folder. The service can do it too.

## 0.5.0

### New
- iX1600: the scanner can save to a shared folder by itself, for example on a NAS, while the computer is off. Add folders under Settings > Scanner; they show up on the touch panel after your profiles. Such PDFs have no text recognition, and the scanner does not protect the folder's password, so use an account of its own. See [docs/advanced.md](https://github.com/Ariazonaa/lectoscan/blob/main/docs/advanced.md#saving-without-a-computer-ix1600).
- Command line: `lectoscan scan`, `listen`, `status` and `info` also work over USB on Windows and Linux.
- Settings > Documents says that only installed languages are listed for text recognition, and a button opens the Windows page to add more.

### Changed
- Photo profiles cut a photo right at its edges. Before, up to 3 mm of the grey feeder stayed around it. Documents keep their margin.

### Fixed
- The file name of a worn receipt takes the date from the till's time stamp, also when text recognition reads its T as a digit.
- Command line: pages saved with `--gray` name their resolution, so programs print them at their real size.
- USB: the first press of the Scan button right after opening the scanner no longer ends in an error (seen on an iX1600).

## 0.4.0

### New
- Windows and Linux: scan over a USB cable, without pairing. Tried on an iX1600 with the Scan button and from the PC; its Wi-Fi has to be off for it. The iX1500, iX1400, iX1300, iX500 and iX100 should work too, but nobody has tried them over USB yet, nor USB in Docker. See [docs/usb.md](https://github.com/Ariazonaa/lectoscan/blob/main/docs/usb.md).
- iX1400: supported over USB, not tested on a real one yet.

## 0.3.3

### New
- PaddleOCR in the app: a second text recognition that reads receipts, tables, small and faint print much better. Load it once under Settings > Documents (13 MB); it runs on your computer.
- Photos without text are turned upright by the faces on them. This runs on your computer; Lectoscan only looks for where a face is, not whose it is.
- Pick your own accent colour for any theme. Its brightness adapts so that everything stays readable.
- Docker image: PaddleOCR now reads the text if there are at least 2 GB of memory. It is better than Tesseract with tables, receipts and faint print, but slower. `LECTOSCAN_OCR=tesseract` switches back. The service without Docker does the same once you add the models.

### Fixed
- iX500: pairing also works after a factory reset. The scanner then refused Lectoscan with status -6.
- `lectoscan-service pair` uses the Wi-Fi password you set for an iX500, iX100 or iX110.
- Receipts: `{sender}` in the file name is now the shop when the receipt names no other sender.
- Till receipts are no longer taken for invoices, and a company below the total is no longer taken for the shop.
- iX1500, iX100 and iX110: the log no longer says double feed detection is off when it stays on.
- When the scanner reports a fault in itself, the message says what to do.
- PDF properties name the scanner that was used. They always said ScanSnap iX1600.
- Home Assistant and the service's AirScan name show your scanner's model instead of always iX1600.

## 0.3.2

### New
- Profiles can save to a WebDAV server such as Nextcloud, alone or next to folders and Paperless-ngx. The service and the Docker image can do it too.
- Optional: a hint when the same dark line shows up on several sheets, which usually means dirt on the scanner's glass (off by default, documents only).

### Fixed
- Receipts fed very crooked (more than 6 degrees) are straightened properly and no longer lose a strip at the end.

## 0.3.1

### New
- Optional: keep the original scans for some days and work on a saved document again without scanning it again (off by default, desktop app).
- Profiles can wait up to 30 seconds before a scan started on the computer or with the shortcut, so you can put the paper in afterwards. Press Scan again to start at once.
- Photo profiles can freshen up faded photos and colour casts (off by default).
- Restoring a backup can replace this computer's scanner identity. A copy of the old one stays.

### Fixed
- Cards and notes turned by up to 12 degrees are cut straight, and wavy coloured sticky notes are cut to their size.
- Light grey letters no longer lose their first line when cropped.
- Pages pulled in askew are cropped and straightened even if a corner lies just outside the scan.
- The thin broken line along the edge of cropped letters is gone or much shorter.
- Opening the scanner's cover during a scan is now named as the reason the scan stopped.
- The receipts list keeps your own columns, their order and the separator when you changed them in a spreadsheet.
- The blank back of a receipt with a torn corner is now recognized as blank and left out.
- A back page with only a small word near the edge is kept. The word was taken for a punch hole and the page left out as blank.
- The dark line under a letter is now also removed on blank back pages that went in at an angle or ran off the side.
- A page with a dark line right at the end of the scan could stay uncropped and without text recognition.
- Saved JPEG files keep their resolution after cropping or turning, so they print at their real size.

## 0.3.0

### New
- New layout of the windows: a sidebar with the pages, the profiles and the scanner's state, the scanned pages in a dock at the bottom, page tools as icons with tooltips, settings in four tabs. Thanks to Josh Kerr.
- Theme "Glass": translucent panels with a crimson accent, also by Josh Kerr. Black stays the default.
- A warning when a sheet was not scanned to its end, for example a narrow receipt that was pulled in askew. The pages are kept.
- AirScan in the desktop app: phones, Macs and other computers can scan through Lectoscan while it runs (Settings > Automation). Off by default, there is no password.
- Profiles that scan as soon as paper is in wait while a phone or another computer is using AirScan, so the paper is left for it. The Scan button still works.

### Better
- Renaming or moving a document under "Recently saved" also updates its line in the receipts list and takes its contact file along.

### Fixed
- Short text such as "1,", "1)" or "11" is no longer missing from the searchable text of PDFs.
- A new receipt no longer replaces the line of an older one that was renamed.
- Umlauts in a receipts list saved by Excel as plain CSV stay intact when the next receipt is added.
- Cards no longer keep a strip of light at one end, and a thin bar printed along the bottom edge of a letter is no longer cut off.

## 0.2.1

### New
- Themes: in the settings under Appearance, choose black (as before), light, dark grey, warm light, high contrast or the same as the system.

### Fixed
- Pressing Stop on the scanner shows "Stopped on the scanner" instead of an unknown error.
- The log says when scanned pages are discarded in the small window or moved to the main window.
- File name from the document: a date the text recognition splits up ("27 . 03.2026") is found, and a misread letter in an authority's or bank's name is corrected when the page has the right spelling elsewhere.
- Lectoscan's profiles on the scanner's panel are no longer made from a shared ScanSnap Cloud profile: the scanner did not keep them, and they carried a copy of that account's sign-in data. Thanks to Josh Kerr.
- Profiles the scanner accepts but does not keep are written once, not again every few seconds. Thanks to Josh Kerr.
- Paperless-ngx: when a tag, correspondent or type is not found, the message says it may only be hidden from the token's user.
- The settings explain the button for uninstalling the old Onyxscan again; 0.2.0 only showed "Uninstall" above it.
- iX1300: starting the scan when paper is put in also works for a sheet in the front slot.
- Sheets of A5 size and larger are cut about 1 mm inside the paper at every edge with no print or mark close to it, so the scanner's shadow no longer leaves a dark line there; other edges keep their margin.
- Where an edge keeps its margin, the dark band of the scanner's backing under it and specks of dust beside the sheet are painted over only past a clear shadow line; next to a mark printed at the edge a thin line stays, the paper and its print are never painted over.
- White letters, also folded ones and pages that are not cut, no longer keep a dark line along one end.
- A sheet printed only on its back now gives its text for the file name too; before, the blank front was read and the log said "no text".
- Letters on grey recycled paper that is clearly darker than the scanner's background are cut too, also when the paper guides hold them close to the side of the scan.
- A sheet running off the side of the scan stays whole instead of being cut along its print or along the end of what the scanner saw; the black line under its end is painted over where the shadow line is clear.
- iX1600: an overlapping sheet, such as one with a sticky note, now shows the double feed warning; the scanner reports it in its status, which 0.2.0 did not read.

## 0.2.0

### New
- A ready-made Docker image for the service, for x86 and the Raspberry Pi: `ghcr.io/ariazonaa/lectoscan-service`.
- A version for macOS 12 and newer (Apple Silicon and Intel), not tested much yet: the app, the command line tool and the service, with the text recognition built into macOS.

### Better
- New installs name letters after their date, sender, kind and subject (profile "Document"); existing profiles keep their file names.
- Scans sent to Paperless-ngx get the date read from the letter as their document date.
- The texts say "computer" instead of "PC", and on Linux and macOS no longer speak of Windows: start at login, the menu bar and the ⌃⌥⌘ keys on a Mac.

### Fixed
- The small window grows with the fields read from the letter and the page hints, so the Save button is no longer cut off.
- The buttons under the page in the main window stay on one line in German too; buttons not shown take no room.
- The log only says "with text recognition" when text was read; without Tesseract it warns once, and Tesseract installed later is used from the next scan on.
- Test connection works for a Paperless-ngx user who may only add documents; it said the user was not allowed.
- Scans reach Paperless-ngx when the token's user may not view correspondents, document types or tags: those names are left out and listed, the upload no longer fails.
- Paperless-ngx no longer logs a warning about the letter's date in the PDF: the date is now stored as the standard field `dc:date`.

## 0.1.3

### New
- ScanSnap iX2500 support, not tested on a real scanner yet: pairing with a confirmation on the touch panel, scans from the PC and with the Scan button.
- The iX2500's certificate is remembered when pairing; a scanner showing another one is refused until you forget it in the settings.
- ScanSnap iX1300 support, not tested on a real scanner yet: scans from the PC and with the Scan button, from the top chute and the front slot, after a one-time setup with ScanSnap Home.
- ScanSnap iX500 support, not tested on a real scanner yet: pairing with the scanner's Wi-Fi password, scans from the PC and with the Scan button.
- ScanSnap iX100 and iX110 support, not tested on a real scanner yet: one side, one sheet after the other, 300 dpi.

### Better
- The search in the settings names the model of every scanner it finds.
- `lectoscan find` says whether a scanner is untested and whether a computer is using it.
- The setup says what happens on scanners without a touch panel (iX1300, iX500, iX100), and the app remembers the model of the scanner between starts.

## 0.1.2

### New
- Scanner info in the settings: model, firmware, sheets scanned, roller set wear (change at 200,000).
- Save one scan to several places at once (folders and Paperless-ngx), or pick them after the scan.
- Continue scanning: add more stacks to the same document, then press Finish.
- Start scanning as soon as paper is in the feeder.
- After saving: open, show in folder, open with a program, e-mail as attachment, or print.
- Notification when a scan was saved with no window open.
- Fix what was read (date, sender, subject, amount) before saving, or read the pages again.
- Marks on pages that need a look: blank, too dark, askew, maybe two sheets.
- Punch holes are removed.
- Double feeds are reported; the pages before them are kept.
- Keyboard shortcut to scan (off by default).
- Optional sharper text.
- ScanSnap iX1500 support (not yet tested on a real device, reports welcome).

### Better
- Grey documents get a grey colour profile.
- The profile bar fits six profiles.
- `lectoscan info` shows model, firmware and the sheet counter.

### Fixed
- Sheets fed without the paper guides were left uncut or cut into the paper.
- When ScanSnap Home had taken the scanner, Lectoscan did not offer to quit it.
- The small window no longer flashes black when it opens.
- The large page view counted the blank pages that are left out.
- Windows: the app could crash while reading the text of a scan, for example after the OCR languages were shown in the settings.

## 0.1.1 – 2026-12-18

### New
- File names from the document: date, sender, type, subject, amount, shop.
- White background: grey paper and shine-through are cleaned away.
- Send PDFs straight to Paperless-ngx.
- Automatic colour and black and white per page (black and white letters are about 20 times smaller).
- Receipts into a CSV list, business cards as vCard.
- Split a stack into several documents at separator sheets or every few pages.
- Automatic profile: tells business cards, receipts, photos and letters apart and files each its own way.
- Page editor: zoom, crop by hand, straighten, join pages, add pages from files, undo.
- Recently saved list: open, rename, move.
- File size levels and high compression (a colour letter page about 10 times smaller).
- PDF metadata (title, sender, subject, date) and text recognition languages to choose.
- Headless service for Raspberry Pi, NAS and Docker, with AirScan for phones and Macs.
- Local API, command line scans and Home Assistant via MQTT (all off by default).

### Better
- Pages are also straightened by their lines of text.
- The searchable text keeps all scripts (Cyrillic, Greek, Polish …); PDFs are now PDF/A-2u.
- The profile editor keeps Save and Cancel in view.
- Updates can be installed from the settings too.

## 0.1.0 – 2026-12-17

First public release. Onyxscan scans with the ScanSnap iX1600 over Wi-Fi, without ScanSnap Home,
an account or a cloud, on Windows 10/11 and Linux.

- **Scan button on the panel** or scanning from the PC. Onyxscan pairs as its own user on the
  touch panel, and your Onyxscan profiles show up there to choose from.
- **Profiles** with folder, file name, 150/200/300/600 dpi, colour or grey, both sides or front only,
  PDF or JPEG, and a panel icon; take over your ScanSnap Home profiles with one click.
- **Clean pages**: cut to the paper (letters, folded and punched paper, receipts, envelopes, business
  and plastic cards, coloured paper), straightened, turned upright by reading the text, blank back
  sides left out (handwritten notes and pencil stay).
- **Searchable PDFs** with local text recognition (Windows OCR, Tesseract on Linux); **PDF/A-2b** for
  archiving, or a password (AES-256, kept in the system's password store).
- **Fast**: pages are prepared while the scanner is still feeding; a small window shows the progress.
- **Quiet in the background** in the notification area with a few MB; reconnects on its own after the
  scanner or the PC wakes up, or the network was gone.
- **Updates** once a day (can be turned off), installed only on your click, signed and bound to their
  version.
- English and German. Command-line tool `onyxscan` included.

Known limits: only the iX1600 for now (other ScanSnap models are planned, see the README); the
installer is not code-signed, so Windows SmartScreen may warn once (see the README).
