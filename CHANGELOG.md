# Changelog

Newest version first. The release workflow takes a version's section (`## <version>`) as the
release notes, which the app also shows in its update note.

## Unreleased

First public release (this section becomes `## 0.1.0`). Onyxscan scans over Wi-Fi with the
ScanSnap iX1600, from the PC and from the panel's Scan button: own pairing on the touch panel,
cropping and straightening, automatic turning, searchable PDFs, blank page removal, grey conversion,
installer for Windows and packages for Linux. Added since the first internal build:

- Tighter cropping: a sheet lying straight in the feeder keeps only about 1 mm of the feeder
  around it (a turned sheet still 3 mm), and the scanner's bright glow in front of a sheet and
  the shadows along its edges no longer count as paper (business cards come out about 3 mm
  smaller). Folded letters on greyish paper, whose top edge does not show on the light feeder,
  are now cropped too instead of staying uncut.
- Torn-off receipts (no straight top or bottom edge, the end running out of the scan) are now
  cut to their two side edges and straightened instead of staying uncut; the full length stays.
  Punched letters on grey recycled paper, as dark as the feeder, are now cropped too.
- A sheet lying so close to a side of the scan that no feeder shows beyond its edge (an askew A4
  page with a corner right at the border) is now cropped instead of staying uncut. Sheets that
  really stick out of the scan still stay as they are.
- Nearly empty back sides of letters (only punch holes, a small code, a short reference line,
  the front shining through) are now cropped to the sheet: with no print at the top, the trailing
  edge was the only line across, and the sheet's top is now taken from where its side edges end.
  They no longer stay uncut.
- Dark and colourful plastic cards (bank cards, ID cards) are now cropped and straightened like
  business cards instead of staying feeder-wide: a card whose four edges stand out clearly
  against the light feeder is cut to them, rounded corners included. A dark photo on a light
  sheet is still not taken for the sheet.
- Coloured paper (sticky notes in light cyan, yellow or pink, coloured forms) is now cropped and
  straightened instead of staying feeder-wide: it was hardly darker than the feeder in grey, its
  colour now counts too. A plain coloured sheet now counts as a blank page (its colour is no
  content); writing on it still counts, measured against the paper's own colour. With cropping
  switched off, a blank sticky note on the feeder counts as blank too. White pages with large
  coloured areas are still cut as the whole sheet.
- White envelopes with handwritten notes are now cropped and straightened instead of staying
  feeder-wide: the turn now follows the envelope's sides even when the dark shadow under its
  trailing edge runs a little out of square, and handwriting near its invisible top edge no
  longer counts as that edge. Business cards also come out straighter (the turn now follows
  their edges more closely, often by a few tenths of a degree).
- A page whose only text is a number (a reference number with a page number, often printed
  sideways along the edge of a form) is no longer turned onto its side: the turn now needs some
  letters, digits alone are no evidence.
- Blank page removal ignores punch holes: the dark rims, torn edges and bent flaps of filed
  letters' holes near an edge, and short bars printed right at the paper's edge for the mailing
  machine, no longer make an empty back side count as content. Text, page numbers, signatures
  and pencil notes next to the holes still do.
- Blank page removal keeps back sides with a note in pencil or light ballpoint: a word written
  in light grey, thin strokes was taken for creases and the page left out. Strokes close together
  that bend and run in several directions, or that run in different directions with one as dark
  as print, now count as writing; creases, fold lines, paper edges and shine-through still do not.
  A single short tick alone still leaves a page blank.
- Pages are ready much sooner after a scan: each page is cut, checked and turned as soon as its
  sheet has been read, several pages side by side, while the scanner feeds the next sheet (32
  made-up pages at 300 dpi: about 2 s instead of 11 s; with sheets fed at the iX1600's pace the
  pages are there about 2 s after the last sheet instead of 13 s).
- A scan started with the scanner's button shows at once that it runs: the small window (or the
  main window, as set) opens right away with "Scanning …", then "Preparing pages (12 of 32)"; the
  tray icon's tooltip and the main window's status say the same.
- A back side whose text does not tell which way up it is (little or no text) now takes the turn
  of its sheet's front, so the back of an upside-down sheet is turned with it.
- Upside-down pages full of dates, amounts and tables (statements, forms) are now turned upright
  on Windows too: read upside down, their digits came out as letter-like "words" that counted
  almost as much as the real text, so the page was left as it was.
- The diagnostics log names every page turned upright after a scan (sheet, side, angle).
- An empty feeder (paper not far enough in) is logged as a note, not as an error.
- The search sends all three ScanSnap discovery probes (`VENS`, `ssNR`, `V2ss`, as ScanSnap Home
  does) instead of only `ssNR`. Other ScanSnap models that answer (for example iX1300, iX500, iX100)
  are now listed in the settings' search as "not supported yet" instead of not at all; Onyxscan
  still connects only to the iX1600 (and other `ssNR` models). New `onyxscan find --all` prints every
  reply with model, dialect, ports and a hex dump without addresses, MAC or serial number, for
  reporting another model; `onyxscan find` with `--ip` asks only that address.
- PDFs are now PDF/A-2b, the archive format (checked with veraPDF): same look and size, plus
  title, date and program in the file's properties. Alternatively a profile can save PDFs with a
  password ("PDF protection" in the profile editor: "Archive (PDF/A)" or "With password"):
  encrypted with AES-256, opening needs the password, everything else (printing, copying) stays
  allowed. PDF/A and a password exclude each other. The password is kept in the system's password
  store (Windows Credential Manager, Secret Service on Linux), never in the settings or a backup;
  button scans use it without asking. Without a stored password (for example after moving to
  another PC) Onyxscan saves nothing unprotected: it says so and keeps the pages.
- Without a tray icon (Linux), closing the window during a running scan asks first as well.
- Linux without a notification area (for example GNOME without the AppIndicator extension):
  closing the main window while scanned pages are not saved yet now asks first ("Quit anyway?")
  instead of quitting and losing them. "Back" keeps the window open; without unsaved pages, or
  with a tray icon, closing works as before.
- The profiles appear on the scanner's touch panel, in the app's order, with their names,
  resolution, colour and sides, and the panel's Scan button scans with the profile chosen there
  (it becomes the active one in the main window too; if the scanner cannot tell, the active one is
  used as before). Onyxscan writes them after changes (a few seconds after the last edit, never
  during a scan) and when it connects and the panel shows something else, only while Onyxscan is
  the user selected on the panel, with a backup of the scanner's user list first; other users'
  profiles stay as they are. "Write the profile again" writes all of them. New setting "Show
  profiles on the scanner's panel" (on); off, the panel shows only "Onyxscan" as before. Each
  profile keeps its own ID on the panel when it is renamed or moved.
- Each profile has its own icon on the scanner's panel: "Icon on the panel" in the profile editor
  offers Document, Business card, Photo, Receipt and Magazine (the icons ScanSnap Home's own
  profiles use) or any other number from 1 to 30. New profiles get the document icon, the photo
  profile among the first profiles the photo icon. Taking over profiles from ScanSnap Home takes
  their icon along. Changing only the icon writes the panel again.
- Command line: `onyxscan panel write <name>[:<dpi>:<color|gray>:<both|front>:<icon>] ...` puts several
  Onyxscan profiles on the scanner's touch panel (backup of the user list first; other users'
  profiles stay as they are), `onyxscan panel current` shows the profile selected on the panel.
  Not yet tried on the iX1600.
- "Save diagnostics" in the settings ("Report a problem") writes one text file for bug reports:
  version, system, web view, scanner model and firmware, connection state, settings without folders
  or identity, and the app's log. Onyxscan now logs the important events (start, connection
  changes, scans, saving, updates, text recognition failures, crashes) to `logs/onyxscan.log` in
  its app folder (at most 256 KB plus one older file). Addresses, IDs, serial numbers, user and
  computer names, folders and file names are replaced by placeholders when a line is written.
  The bug report form asks for the file.
- The small window after the panel's Scan button saves with the profile the scan was made with
  (folder, file name, format, processing), also when another profile is chosen in the main window
  meanwhile; "Save at once" too. If that profile was deleted in between, it saves with the active
  one and says so.
- `onyxscan capture redact <in> <out>` writes a copy of a packet capture that is safe to post in a
  public issue: addresses, IDs, names, Wi-Fi names, serial numbers and the scanned images are
  replaced or blanked, consistently and with the same lengths, so the copy can still be analysed.
  `onyxscan capture analyse` replaces the Python capture tools (pcap and pcapng, all three
  ScanSnap dialects); the repository no longer needs Python for them.
- JPEG profiles with `{nr}` in the file name: each page takes the next free number (`Foto_1.jpg`,
  `Foto_2.jpg`, ...) instead of a double number (`Foto_1_01.jpg`); numbers already taken are
  skipped, nothing is overwritten. Names without `{nr}` stay `Name_01.jpg`, `Name_02.jpg`, ...
- Text recognition on Linux: Tesseract gets the page's real resolution, and a Tesseract run that
  takes longer than 3 minutes is ended (the page then has no text layer, no error).
- Windows: when text recognition is missing for one of the user's languages, the settings say so
  and show the PowerShell command that adds the language pack.
- Pages scanned from the main window are no longer lost when the window is closed (or switches
  language) while the scan runs: the reopened window shows them.
- Licence notices of all included libraries (`THIRD_PARTY_NOTICES.md`) come with the app and each
  release, next to an SBOM; the program files list their dependencies (cargo-auditable).
- 200 dpi (tested on the iX1600) in addition to 150, 300 and 600; the profile editor sets the
  resolution with a slider that snaps to these steps.
- Linux packages: the package description and the menu entry's comment are in English.
- Autostart survives reinstalling and updating: the installer removes the entry when it replaces an
  older version; Onyxscan puts it back at start when the setting is on.
- Profiles ("Vorlagen"): named sets of folder, file name, resolution, colour, sides, format and
  processing, chosen at the bottom of the main window; the panel's Scan button uses the one chosen
  last. The settings list, edit, order and delete them, and take over ScanSnap Home's profiles
  (read only, with what differs shown before taking them over). Profiles can save JPEG, one image
  per page. On updating, the four former quick choices become the first profiles, with the folder
  and file name in use.
- Windows: the installer asks before installing Microsoft WebView2; with No, Onyxscan is installed
  anyway (silent installs ask nothing and install it as before).
- English user interface. Onyxscan follows the system's language (German on a German system,
  English otherwise); the settings can fix it to Deutsch or English, and the windows switch at
  once. The installer speaks English or German too. File name patterns also accept `{date}` and
  `{time}`. The command-line tool speaks English; its German option names still work.
- In-app updates: Onyxscan looks for a new version at start and once a day (can be turned off) and
  installs it only on a click. Updates are signed, and each signature names its version: a changed
  download, or an older version passed off as a new one, is refused. Before
  installing, the app's files are copied to `backups/vor-update-…`, and never while a scan runs or
  scanned pages wait unsaved. On Windows the installer runs silently and the new version starts on
  its own and says it was updated; a progress line shows the download.
- A file name that is a Windows device name (`NUL`, `CON`, `COM1`, `LPT1`, …) gets a `_` after it
  (`NUL_.pdf`): Windows 10 took `NUL.pdf` for the device, and the scan was gone without an error.
  "Open" in the window opens only saved PDF and JPEG files and existing folders.
- Reconnects within about 2 seconds after the scanner is back on the network (before: up to
  14 seconds): a quick look at the remembered address first, a search for a new address at most
  every 30 seconds.
- Settings are read value by value: a value an older or newer version cannot read keeps its
  default instead of resetting all settings, and values written by a newer version survive saving.
- The main window closes for real: in the notification area Onyxscan needs a few MB instead of
  about 160 MB (Linux: about 140 MB instead of 320 MB, as WebKit's libraries and network process
  stay). Pages, order, turns, name and folder are kept for when it opens again.
- Cropping keeps about 3 mm of the scanner background around the paper and finds faint paper
  edges (white card on the light feeder) instead of cutting at the nearest text line.
- Safer against other devices on the network: a scan stops after 1000 sheets or a page side of
  more than 128 MiB (the pages read so far are kept), a search keeps at most 256 replies, and
  names a device announces show only printable characters. `onyxscan capture analyse` and
  `capture redact` no longer crash or take gigabytes on damaged or crafted capture files.
