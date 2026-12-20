# Changelog

Newest version first. The release workflow takes a version's section (`## <version>`) as the
release notes, which the app also shows in its update note.

## 0.1.2

- **ScanSnap Home took the scanner**: when ScanSnap Home is running and chosen on the panel, the main window now
  offers "Quit ScanSnap Home" too and says to choose Onyxscan on the panel afterwards (before, only a plain
  "Onyxscan is not chosen" was shown).
- **ScanSnap iX1500 support (new, untested on a real device)**: Onyxscan now also connects to the
  iX1500, built from the bytes and sequences that scansnack documented for it: its own way of
  connecting and pairing, no `F1`, the longer VPD read, its scan area and mode blocks, the Scan
  button that arrives as a network notice, and pages that come upside down and are turned upright.
  The model is named in the status ("Connected to ScanSnap iX1500"), on the Scanner card (with a
  note that it is untested) and in the diagnostics; other models found by the search still say
  "not supported yet". The iX1600 talks exactly as before (a test compares every byte). If you own
  an iX1500, please tell us how it went: there is a new "Scanner report" issue form.
- **Check what was read before saving**: the main and the small window show what Onyxscan read
  from the document (date, sender, kind, subject, amount, shop; a business card's name, company,
  e-mail and phone) as small fields under the file name: only those the profile's name pattern,
  its PDF metadata, its receipts list or its contacts use. A corrected field changes the
  suggested name, the PDF's metadata, the receipts list's line and the contact; *Reset* brings
  back what was read. *Read again* reads the pages anew with their turns as shown (after turning
  or cutting one), optionally in another installed text recognition language, which then also
  goes for the saved document's text layer.
- **Hints on the pages**: thumbnails get a small mark with the reason in the tooltip, never a
  popup: a blank page that stays in, very dark or very light, maybe still askew, turned by its
  text, hardly any text on a document profile, or much longer than the other sheets (maybe two
  sheets at once; judged by the length only). *Check marked pages* in the main window shows just
  those; the small window says how many there are.
- **Scanner details**: the Scanner card in the settings shows the model, the firmware, the Wi-Fi
  connection and the sheets scanned in total (one per sheet, both sides count once), read from the scanner when Onyxscan connects and after
  each scan. A bar shows how far the roller set is along (change at 200,000 sheets), counted for now
  since the scanner was new; resetting it after a change follows in a later version. From 190,000
  pages on, the main window shows a quiet reminder with "Later", never a popup.
- **Automation**: `GET /api/v1/status` and the MQTT state carry `pages_total`; `onyxscan-service
  status` prints it.
- **Command line**: `onyxscan info` prints the model, the firmware and the page counters (never the
  serial number).
- **Several targets per profile, chosen after the scan if you like**: a profile now saves to a
  list of targets instead of one folder: any number of folders plus Paperless-ngx (say the NAS,
  a folder on this PC and Paperless). Every target gets the same file under the same name; the
  first folder is the main one (numbering, receipts list and contacts). If a target cannot be
  reached, the others still save and Onyxscan names the one that failed; only when none took the
  document do the pages stay, as before. The list of recently saved documents shows the copies
  too, and JPEG files and split scans go everywhere as well. New profile option *Ask where to
  save after the scan* (like ScanSnap Home's Quick Menu): the small and the main window then show
  the targets as checkboxes, together with the extra folders you keep in the settings and
  *Choose folder …*; Onyxscan remembers your last choice per profile. *Save right away* and the
  headless service use the profile's targets without asking. Existing profiles keep saving
  exactly where they did, and an older Onyxscan still finds the main folder.
- **Continuous scanning, sheet by sheet** (both off until switched on in a profile): *Continue
  scanning* keeps the document open when the feeder runs empty; the small window (or the main
  window) says "Insert more paper and press Scan, or Finish", the panel's Scan button and *Scan
  more* add the next stack to the same document, *Finish* saves it as one. Without new paper it
  is saved by itself after 5 minutes (setting: 1 to 30 minutes or never; the main window only
  ends the wait and keeps the pages for checking). *Scan as soon as paper is in the feeder*
  starts the scan without pressing Scan, after a short wait to square the stack (setting, 2
  seconds), while the profile is the active one; once per insertion, never during a scan, never
  while the small window holds unsaved pages of another profile, and after a paper jam only once
  the paper was taken out. Both together scan sheet by sheet. The headless service does both
  too: it saves a continued document after the timeout or when it stops, and logs each step.
- **Punch holes removed**: holes of a filed letter (two or four 80 mm apart, three at 108 mm, also
  torn ones with their flap) near an edge are filled with the paper around them. Only round holes
  in such a row count, so dots, bullets and letters near the edge stay; photos are left alone. New
  profile option *Remove punch holes*, on for document profiles, off for photos.
- **Sharper text**: new profile option that makes print a little sharper and darker (off unless
  you choose it); pictures on the page stay as they are. On made-up soft scans the text
  recognition read up to 4 more of 86 words, never fewer.
- **Fuzzing**: new fuzz targets for MQTT packets from the broker, the eSCL scan settings a client
  posts and the local API's token and scan request (no crashes in 11 minutes each).
- **After saving, like ScanSnap Home's Quick Menu**: a profile can now do something with each
  document once it is saved: open it, show it in its folder, open it with a program you pick
  (say a PDF editor), put it into a new e-mail with the file attached (Windows: the default mail
  program via Simple MAPI, such as Outlook or Thunderbird; Linux: `xdg-email`), or print it
  (Windows: the PDF program's print command; Linux: `lp`). Nothing is ever sent by itself: the
  e-mail opens for you to write and send, and printing always asks "Print 3 pages?" first. The
  small window, the main window and *Recently saved* have the same actions as buttons. Without
  a mail program Onyxscan says so and *Show in folder* is right there.
- **Notification after saving**: when no Onyxscan window is open (say with *Save right away*
  or a scan from a script), a Windows or Linux desktop notification says "Saved: <name> in
  <folder>"; a click opens the file. It names the file and folder only, never what the document
  says. On by default; *Show a notification after saving* in the Scan button settings switches
  it off. With *Save right away*, a small window closed during the scan now stays closed when
  the notification told.
- **Double feeds**: when the scanner pulls in two sheets at once and stops, Onyxscan says so
  ("Two sheets were pulled in at once: the pages so far are kept. Put the sheets back and
  continue scanning") instead of a bare error code, and keeps the pages up to there, as after a
  paper jam. New profile option *Detect double feeds* (on, as in ScanSnap Home); switch it off for
  paper the scanner takes for two sheets, such as envelopes. A refused read now reports the
  scanner's reason instead of a protocol error. Command line: `--no-double-feed`, and `onyxscan
  status` shows the scanner's double feed flag.
- **Scan shortcut**: a keyboard shortcut (say Ctrl+Alt+S, any you choose) starts a scan with the
  active profile, also with the window hidden; the pages go where the Scan button setting says.
  Off until switched on in the settings (*Startup and backup*); a shortcut another program holds
  already is named there.
- **Grey PDFs**: a document whose pages are all grey or black and white carries a grey colour
  profile (sGrey) instead of sRGB, still PDF/A-2u; documents with colour stay sRGB.
- **Punch holes on the iX1600 found**: its backing is white, so a hole shows only as the thin
  shadow of its rim. Such holes are now found by that arc and filled together with it, also on
  the page as it comes from the scanner (before the background is whitened), where the shadow is
  faint and thick; dark holes of other scanners are found as before.
- **Sheets fed without the paper guides cut too**: a sheet lying straight against one side of the
  feed reaches the scan's border there and stayed uncut (or was cut at its text column). It is
  now cut at its other three edges, the touching side stays at the border, so nothing of the
  paper is lost. A turned sheet running off a side, or one wider than the scan, stays as it is.
- **Profile bar fits six profiles**: the *Automatic* profile's line in the bar is short now
  ("Detects the kind"; the full text shows as its tooltip and in the settings), so six profiles
  fit next to Scan at the window's default width. With more profiles than fit, the bar fades out
  at the side where more of them wait.
- **Large view counts the pages of the file**: "Page 1 of 2" and the previous and next page skip
  the blank pages that are left out (before, "Page 1 of 4" counted them). A left-out page opened
  from the strip is still shown, as "Blank page, left out".
- **Name follows a field while typing**: correcting a field read from the document updates the
  suggested file name after a short pause, not only on Enter or leaving the field; a date or
  amount is still checked only then.
- **"Not saved everywhere" said once**: the result names the folder that failed without
  repeating the title in front of it.
- **Small window without a black flash**: it opens once its page is drawn instead of showing an
  empty black window for a moment while it starts.

## 0.1.1 – 2026-12-18

First update: smarter file names, cleaner pages, smaller files, and Paperless-ngx.

- **File names from the document**: new placeholders for a profile's file name take the text of the
  first page, read on your PC: `{docdate}` (the letter or invoice date, else the scan date),
  `{sender}` (such as "Musterwerke GmbH"), `{type}` (Rechnung, Kontoauszug, Bescheid …) and
  `{subject}` (the subject line). In German `{dokdatum}`, `{absender}`, `{typ}`, `{betreff}`. What
  is not found drops out of the name cleanly; your existing patterns stay as they are.
- **White background, no shine-through**: grey or cream paper becomes white, fold shading and the
  print of the back shining through disappear, while print, pencil notes, photos and coloured logos
  stay as they are. Text recognition reads better, and pages get smaller (a letter about 35-45 %).
  On by default for document profiles, off for photos and JPEG; a switch in each profile.
- **Paperless-ngx**: a profile can send its PDFs straight to Paperless-ngx instead of (or as well
  as) a folder, with correspondent, document type and tags by name. The API token is kept in the
  system's password store; HTTPS unless you type `http://`; "Test connection" in the profile
  editor. If sending fails (offline, wrong token, server error), the PDF goes into the profile's
  folder and Onyxscan says why, so no scan is lost. Saving into Paperless's consume folder works
  as before.
- **Automatic colour and black and white**: two new colour modes for profiles. *Automatic* looks
  at each page after cleaning: colour where there is colour on it (a logo, a stamp, a photo, a
  highlighter, a signature in blue), grey for grey pictures, and black and white for plain text,
  which makes a letter page about 20 times smaller than grey (CCITT Group 4 in the PDF, still
  PDF/A and searchable). *Black and white* does that for every page. Pencil and light print stay
  visible. JPEG files of black and white pages are grey. ScanSnap Home profiles with automatic
  colour or black and white are taken over as such.
- **Receipts and business cards read out**: two new switches per profile, both off until you turn
  them on. *Read receipts* adds a line per saved receipt to `belege.csv` (`receipts.csv` in
  English) in the profile's folder: date and time, shop, total, currency, payment (Bar, EC,
  Karte), VAT 7 % and 19 % with their net amounts, other rates, tip, and litres and price per
  litre on fuel receipts. UTF-8 for Excel, `;` between columns, decimal comma in German; saving a
  file of the same name again replaces its line. *Read business cards* writes the contact of both
  sides of a card as a vCard (`.vcf`) next to the PDF or JPEG: name, company, job title, phone,
  mobile and fax, e-mail, website and address. Everything is read on your PC. New file name
  placeholders `{amount}` and `{shop}` (`{betrag}`, `{haendler}`) take a receipt's total and
  shop.
- **Text in every script**: the searchable text of a PDF keeps letters outside Western European
  ones, such as ł, ő, ě, Cyrillic and Greek, so they can be found and copied (before, ł became l
  and Cyrillic was lost). The text sits on the words as before. PDFs without a password are now
  PDF/A-2u (every character maps to Unicode); a file with text grows by about 2 KB.
- **Text recognition languages**: a new "Text recognition" card in the settings reads either
  automatically (as before: the languages set up in Windows, on Linux German and English) or in
  the languages you tick among the installed ones, the first being the main language. Windows
  lists its installed OCR languages and says how to add more (Settings → Time & language →
  Language & region, with "Optical character recognition") and which wanted ones are missing;
  Linux lists Tesseract's languages and gives the `apt install` line for missing ones. With
  several Windows languages a page is read in the main one first, and in the others only when
  that reading is poor; the best reading wins.
- **PDF metadata from the document**: PDFs now carry what the letter says about itself: the title
  "{type} {sender}" when both are found (else the file name), the sender as author, the subject
  line as subject, and the kind, the profile's name and the document date as keywords, so file
  managers, exiftool and DMS imports can show and search them. The creation date is the scan
  time, and the document's own date is stored as `onyxscan:docdate` in the XMP. PDF/A stays
  valid; in PDFs with a password all metadata is encrypted too. A switch in each profile ("Write
  document details into the PDF"), on by default.
- **Several documents in one stack**: a profile can split a scan into several PDFs, at separator
  sheets, after every sheet or every few pages. A separator sheet is a sheet blank on both sides
  (a blank back side alone does not split) or the printable separator sheet with its QR code
  (`docs/separator-sheet.pdf`, also in the profile editor); it is never saved. A QR code
  `ONYXSCAN-SPLIT:Name` names the next document. Each document gets its own name from the pattern
  (its own `{nr}`, sender, type …). The small window and the main window show how many documents
  and pages; if one cannot be saved, those before it stay saved and the rest stays in the window.
  Saving right away after the Scan button splits the same way.
- **Recently saved**: "Recently saved" in the main window lists the last 50 documents with time,
  profile, pages and where they went (folder, Paperless-ngx with its task). Open a file, show it in
  its folder, rename it (the extension stays; names Windows refuses or that are taken are refused)
  or move it into another profile's folder. Files deleted or moved outside Onyxscan show as missing
  and can be taken off the list. The tray menu offers the last five, the small window after saving
  a link to the list. The list (`history.json` in the app folder) holds no page images; the
  diagnostics only say how many entries it has.
- **Install updates from the settings**: the Updates card shows "Install and restart" next to "Version x is
  available", not only the bar in the main window.
- **Profile editor tidied up**: Save and Cancel (with any error above them) stay in view at the
  bottom while the long editor scrolls; PDF protection moved to the left column, so both columns
  are about as long; reading receipts and business cards got a row of its own; "Print separator
  sheet" is a button. After saving, the notes about Paperless and receipts stay as narrow as the
  file path, one line per document.
- **Straight by the text lines**: "Straighten" now also levels a page by its lines of text where
  no paper edge can be seen (a sheet as wide as the scan) or where the print itself is askew on
  the paper (a crooked copy), up to 5 degrees. Pages with only a few words, blank pages and
  photos stay as they are; business cards keep going by their edges. Photo profiles are never
  turned by text. The searchable text stays on the words, as recognition reads the straightened
  page.
- **Without a PC: Raspberry Pi, NAS, Docker**: the new `onyxscan-service` runs Onyxscan without a
  window on Linux (x86_64 and ARM64). The Scan button on the scanner then works with no PC
  switched on: each scan is prepared as in the app and saved right away with the profile chosen on
  the panel, into its folder (also a mounted network share) or to Paperless-ngx. It connects again
  on its own, logs to the journal or `docker logs` (redacted like the app's log), and a stop lets a
  running scan finish; a scan that cannot be saved goes into a fallback folder. Settings come from
  a backup of the desktop app (`onyxscan-service import`), the Paperless-ngx token and PDF password
  from a `secrets.json` only its owner can read or from the environment. With a systemd unit
  (`packaging/linux/onyxscan.service`) and a Dockerfile (`packaging/docker/Dockerfile`, with
  Tesseract); see "Without a PC" in the guide.
- **Automatic profile**: a new profile "Automatic" (last in the list and on the panel) scans in
  colour at 300 dpi on both sides and recognises each document by its paper: a business card by
  its size (about 85 x 55 mm), a till receipt by its narrow, long shape or its words (total, VAT,
  receipt number, till), a photo by being mostly picture with little text; everything else is a
  document. Each document is then saved with the profile meant for its kind: its folder, file
  name, format, destination, colour mode, cleaning, text recognition, reading of receipts and
  business cards, and its own splitting (receipts one per sheet, for example). The automatic
  profile's own splitting (at separator sheets) tells where one document ends. Each profile has a
  new choice "Use for" (documents, receipts, business cards, photos or nothing); if several are
  set for the same kind the first counts, and a kind without a profile goes to the documents
  profile (else the first profile). Existing profiles get it once from their panel icon
  (business card, receipt, photo, document); their names, folders and patterns stay. Profiles
  imported from ScanSnap Home get it from their document type or name (Visitenkarten,
  Quittungen, Fotoalbum …). The small window and the main window show what each document was
  recognised as and with which profile it will be saved, with a list to pick another one before
  saving; the log names only the kinds. The automatic profile can be renamed, moved or deleted
  like any other; once deleted it does not come back.
- **Scan from phone, Mac and Linux (AirScan/eSCL)**: `onyxscan-service` also offers the scanner on
  the local network as an AirScan (eSCL) scanner, found by itself as "ScanSnap iX1600 (Onyxscan)":
  macOS Image Capture and Preview, SANE's `airscan` backend on Linux (Simple Scan, `scanimage`),
  eSCL apps on phones and tablets, Windows 11 (best effort). Feeder single or double sided, 150 to
  600 dpi, colour, grey or black and white, JPEG per page or one searchable PDF, with the app's
  cropping and turning; nothing is saved on the service's machine. One scan at a time: busy while
  the button or another computer scans, and the button waits for an AirScan scan. AirScan has no
  password, so anyone on the local network can scan; connections from outside it and requests from
  web pages are refused, and `--escl off` switches it off. Port 8080 (or a free one), address and
  name can be set.
- **Fix pages before saving**: the main window's review got a page editor. Double-click a page (or
  "View large") for a large view: fit, 100 %, zoom with the mouse wheel or by pinching, drag to
  move, arrow keys for the other pages, Esc to close. "Crop and straighten" there shows the page as
  scanned with the frame the automatic cut took: drag its corners or edges (also with the arrow
  keys), turn the page by up to 10 degrees in steps of 0.1 against a grid, or go back to the
  automatic cut or the whole page uncut. Two pages chosen with Ctrl+click join into one, side by
  side or one above the other (a folded A3 sheet, both sides of a card), and split again until
  saved. "Add pages" puts JPEG and PNG files, and on Windows the pages of PDF files, after the
  chosen page; they are saved like scanned pages (text recognition, metadata). In a scan split
  into several documents a page moves to another document by dragging it there or with "Move to
  document …". Every change can be undone with Ctrl+Z until the document is saved. Onyxscan now
  holds each page as scanned next to the prepared one while it waits in the window: about 0.7 MB
  more per colour page at 300 dpi (measured on made-up pages: 50 pages 36 MB more, 62 MB in all).

- **Smaller PDFs: file size and high compression**: each profile has a file size from
  "Smallest" to "Highest quality" (like ScanSnap Home's compression level, taken over when a
  ScanSnap Home profile is imported). "Normal" writes the PDFs as before; "Small" and "Smallest"
  compress colour and grey pages more (about 30-45 % smaller), the higher levels keep cut and
  cleaned pages at a higher JPEG quality. The new switch **High compression** (off by default)
  stores pages that are mostly print as a sharp black and white text layer in the text's own
  colours over a small background, the way DjVu does: a colour letter page at 300 dpi becomes
  about 70-110 kB instead of 850-1100 kB, a nearly blank back about 15 kB, still PDF/A and
  searchable. Photos and pages that are mostly picture stay as they are.
- **Scripts and Home Assistant**: a new "Automation" card in the settings (off by default) and
  `ONYXSCAN_API` / `ONYXSCAN_MQTT` for `onyxscan-service`. The local API on `127.0.0.1:8765`, with a
  token shown once (*New token* replaces it), tells the status, the profiles and the recently saved
  documents, scans and saves with a profile as the Scan button would (`POST /api/v1/scan`), and
  streams events: scan started, pages ready, saved, failed. Requests from web pages are refused.
  `onyxscan-service scan --profile Documents` and `onyxscan-service status` use it from a shell
  script or a cron job. MQTT with Home Assistant discovery (TLS with `mqtts://`) shows Onyxscan as a
  device with scanning, paper in the feeder, connected, the last saved document, an event per saved
  or failed scan and a button per profile ("Scannen: Dokumente") that scans with it; `offline` when
  Onyxscan stops or goes away. Only names, page counts, times and profiles go out, never a
  document's text, and topics carry the installation's id, not the scanner's serial number.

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
