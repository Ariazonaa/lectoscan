# Competitor deep-dive: scan software

Research notes (2026-12-13) for planning Lectoscan. The goal is to know what the best scan software on the market
does, where it falls short, and which ideas Lectoscan should copy or beat. Companion documents:
`scansnap-home-features.md` (ScanSnap Home inventory from its installed files),
`scanners-*.md` (which scanners Lectoscan could support) and the feature plan in `roadmap.md`.

Method: official product pages, manuals, changelogs and help pages first, then reputable reviews (TechRadar,
Windows Central, ITPro, Fstoppers), then forums and user reviews for weaknesses. Every claim carries a source URL.
**(uncertain)** marks claims that come only from search snippets, third-party listings, conflicting sources,
or that were not confirmed. **(snippet)** means the URL was seen in search results but the page itself could not
be opened (403 or redirect). Prices were seen on 2026-12-13 unless stated otherwise and change often.

"Lectoscan today" means Lectoscan as of 2026-12-13: scan from the PC and from the scanner's Scan button over Wi-Fi
(iX1600), one Lectoscan profile on the touch panel, presets Document / Photo / Simplex / Grey in the app, crop
and deskew to the paper edge, auto-rotation by OCR, searchable PDF (Windows OCR or Tesseract, locally), 8-bit
grey, blank page removal with review, folder choice with the last five folders, file name template
(`{datum}`, `{zeit}`, `{nr}`), backup/restore, Windows installer, Linux packages, command line (`lectoscan`).

## Contents

1. Key findings
2. Product profiles
   - Vendor software: ScanSnap Home, PaperStream (IP, Capture, Capture Pro, ClickScan), Epson ScanSmart and
     Document Capture Pro, Brother iPrint&Scan, Doxie, Canon CaptureOnTouch, HP Smart
   - Independent desktop apps: NAPS2, VueScan, ExactScan, gscan2pdf / scantpaper, GNOME Document Scanner,
     KDE Skanpage and Skanlite
   - OCR suites: ABBYY FineReader PDF, Readiris
   - Mobile and OS scanning: Adobe Scan and Acrobat, Microsoft Lens / OneDrive / Windows Scan, Apple (Image
     Capture, Continuity Camera, Notes, Preview), Genius Scan, Scanner Pro, Google Drive scanner, ML Kit and
     Scanbot SDKs
   - Archive capture: Paperless-ngx (consume folder, barcodes, API, mobile apps), plus DEVONthink, docspell,
     Paperwork
   - Building blocks and helpers: OCRmyPDF, unpaper, Scan Tailor Advanced, scanservjs, scanbd/insaned,
     open-source ScanSnap Wi-Fi projects
3. Feature matrix
4. Best-in-class ideas worth copying or beating
5. Where Lectoscan can be unique
6. Best sources

---

## 1. Key findings

- **Nobody else drives an iX1600 over Wi-Fi without ScanSnap Home.** ScanSnap has no TWAIN/ISIS driver on
  Windows or macOS, so NAPS2, ABBYY, Readiris and other TWAIN/WIA apps cannot see it
  (https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/27610858674713-Does-the-ScanSnap-Series-support-TWAIN-or-ISIS
  (snippet); https://www.pfu.ricoh.com/global/scanners/scansnap/ix1600/). VueScan supports the iX1600 on
  Windows, macOS and Linux, **USB only** ("Network: No",
  https://www.hamrick.com/vuescan/fujitsu_scansnap_ix1600.html). The open-source Wi-Fi projects are protocol
  tools or daemons for other models (scansnack, panelbeater, ix1300-wifi, ix500-netscan; see 2.6), not
  full apps.
- **ScanSnap Home has no Linux version** and ABBYY FineReader for ScanSnap was dropped in 2026 (Office
  conversion without ABBYY since 3.6.0, 2026-03-03, https://www.pfu.ricoh.com/imaging/ss_hist/en/win/index.html).
- **The hardware is praised, the software is criticised**: crashes, background processes without Quit,
  nagging notifications, slow OCR, Wi-Fi drop-outs, inaccurate auto titles
  (https://mjtsai.com/blog/2024/07/11/ricoh-scansnap-ix1600,
  https://talk.macpowerusers.com/t/does-anyone-use-scansnap-home-software/8582?page=4,
  https://scansnap-faq.pfu.ricoh.com/).
- **Content-based file naming is rare.** Only ScanSnap Home, Epson ScanSmart and the mobile apps (Genius Scan,
  Scanner Pro, Google Drive) do it; no open-source desktop scanner does.
- **Open-source desktop apps are strong on drivers and PDF basics** (NAPS2: PDF/A-1b to 3u, Patch-T, CLI, SDK,
  eSCL server) **but have no document types, no content naming, no MRC and no scan-button workflow.**
- **Local-first is a selling point**: Microsoft Lens was retired in 2026 for cloud-only OneDrive scanning
  (https://support.microsoft.com/en-gb/topic/retirement-of-microsoft-lens-fc965de7-499d-4d38-aeae-f6e48271652d),
  HP Smart forced an account login (https://h30434.www3.hp.com/t5/Scanning-Faxing-Copying/No-Longer-Able-to-Scan-Without-HP-Account-Login/m-p/7943480 (snippet)),
  and Raven's cloud scanners died with the vendor at the end of 2023 (https://www.twaindirect.org/,
  https://support.neat.com/3-rdpartyscanners/raven-pro).
- **The professional benchmark for image processing and batch separation is PFU's own PaperStream**
  (fi-series only): adaptive binarisation (iDTC), hole-punch removal, barcode/patch/zonal-OCR separation,
  quality-check flags, "Assisted Scan".
- **The benchmark for small searchable PDFs is ABBYY** (MRC plus PreciseScan character smoothing), with Readiris
  iHQC and Acrobat Adaptive Compression as alternatives. Open source has only JBIG2/JPEG optimisation
  (NAPS2, OCRmyPDF).

---

## 2. Product profiles

### 2.1 Vendor software

#### ScanSnap Home (PFU / Ricoh)

Sources: update history https://www.pfu.ricoh.com/imaging/ss_hist/en/win/index.html (opened); product page
http://www.pfu.ricoh.com/global/scanners/scansnap/sshome/; help "What you can do"
https://www.pfu.ricoh.com/imaging/downloads/manual/scansnap_help/en/pc/topic/ope_basic_features.html; detailed
settings https://www.pfu.ricoh.com/imaging/downloads/manual/scansnap_help/en/pc/topic/ope_screen_advanced_setting.html;
PDF options https://www.pfu.ricoh.com/imaging/downloads/manual/ss_webhelp/en/help/webhelp/topic/ope_screen_advanced_setting_pdf.html;
compression FAQ https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/13083450248729-What-compression-formats-and-compression-rates-does-ScanSnap-offer;
ScanSnap Cloud https://www.pfu.ricoh.com/global/scanners/scansnap/sscloud/index.html; iX1600
https://www.pfu.ricoh.com/global/scanners/scansnap/ix1600/; iX2500 https://www.pfu.ricoh.com/global/scanners/scansnap/ix2500/.
Full feature inventory: `scansnap-home-features.md`.

- **Platforms**: Windows 11/10, macOS 12+; mobile app for iOS 18+, Android 12+, ChromeOS (product page).
  No Linux, no TWAIN/ISIS (iX1600 and iX2500 pages).
- **Price/licence**: free with ScanSnap scanners, licence-free since 2.10.0 (March 2023) (update history).
  Proprietary.
- **Scanners**: ScanSnap only. Current version 4.2.0 (2026-12-02) adds iX110; 3.0.0 (2025-06-24) added the
  iX2500; Windows on ARM for iX1600 since 3.7.0 (2026-05-12) (update history, opened).
- **Standout**: automatic document type detection (Documents, Business Cards, Receipts, Photos), each type
  with its own settings and destination, from one button press (help "What you can do", Cloud page). Profiles
  shown as icons on the scanner's touch panel (up to 30 on the iX1600, iX1600 page).
- **Workflow**: profiles hold destination, format, colour and quality; Quick Menu chooses the application after
  scanning; since 3.0.0 Quick Menu also sends to Teams, SharePoint, OneNote, Notion, iCloud Drive (needs the
  local apps) (update history, product page). "Application to run after a scan" per profile; "Drag to send"
  profile (3.4.0). The scanner itself can save to an SMB share without a PC (iX1600, SMB up to 3.0.2,
  needs NTP; added in 2.12.0) but without OCR (iX1600 page, update history).
- **Auto naming**: "Title is generated automatically" ((date)_(title) from the page), scanned date, or custom
  name with date format and serial number; card/receipt names from chosen fields (detailed settings).
  Suggestions learn from user edits (product page). PFU's own troubleshooting lists failure cases: few
  characters, many images, handwriting, faint text, uniform font sizes
  (https://www.pfu.ricoh.com/imaging/downloads/manual/ss_webhelp/en/help/webhelp/topic/tb_img_not_ocr_title.html).
- **Library**: every scan becomes a "content data record" with full-text search, folders and tags (help).
  Skipping it needs "PC (Scan to file)" / Direct save
  (https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/23911336175129). Managed network folders must be
  mounted before ScanSnap Home starts
  (https://www.pfu.ricoh.com/imaging/downloads/manual/scansnap_help/en/pc/topic/ope_mgr_assign_folder.html).
- **Image processing**: auto colour, deskew, auto rotation, blank page removal, bleed-through reduction
  (product page); photo enhancement, red-eye, fading correction, rotation by face detection (detailed
  settings); edge shadow reduction (3.4.0); "Increase text contrast" for pencil text, iX2500/iX2400 only
  (4.2.0); 4.0.0 manual front/back merge for iX2500/iX1600 (update history, opened).
- **OCR**: engine not named; searchable PDF per profile, OCR language per profile; ~27 document languages
  (local inventory). Business card and receipt data extraction with CSV/vCard export (help). Paid
  "ScanSnap AI" cloud OCR appears in the installed strings (local inventory, `scansnap-home-features.md`).
- **PDF**: single or multiple PDFs (split by 1-999 sheets, 1000 pages max), JPEG, Word/Excel/PowerPoint;
  open password up to 16 characters, AES-128 since 2.10.0; PDF/A-1b on Windows only and not together with
  a password (PDF options page). Colour/grey JPEG in 5 levels, B&W MMR (Windows) or ZIP (Mac) (compression
  FAQ). MRC: the FAQ does not mention it; older ScanSnap Manager had "Color high compression", and the
  installed ScanSnap Home has a `TextHighCompression` string **(uncertain whether usable with the iX1600)**.
  No PNG/TIFF output, flagged by ITPro
  (https://www.itpro.com/hardware/printers/ricoh-scansnap-ix2500-review-probably-the-best-compact-document-scanner-you-can-buy (snippet)).
- **Cloud and mobile**: ScanSnap Cloud uploads from the scanner without a PC (on Azure), routes the four types
  to different services (Box, Dropbox, Evernote, Google Drive, OneDrive; receipts to Concur, Hubdoc,
  QuickBooks, Shoeboxed, Xero, Zoho Expense; photos to Google Photos); region-locked, needs an account
  (Cloud page).
- **iX2500 ideas**: "Privacy mode" shows profiles only while the owner's device is connected and deletes them
  afterwards; "ScanSnap Go" applies personal settings when a phone is held near; Wi-Fi setup over Bluetooth;
  Wi-Fi 6, WPA3, TLS 1.3 (iX2500 page; press release https://www.pfu.ricoh.com/global/scanners/news/press250624/).
- **UX highlights**: reviewers find it simple with an easy touchscreen
  (https://www.techradar.com/computing/ricoh-scansnap-ix2500-document-scanner-review).
- **Weaknesses**: PFU's own FAQ lists Wi-Fi disconnects and repeated OS-update breakages
  (https://scansnap-faq.pfu.ricoh.com/); "ugly and awkward", nagging notifications, no TWAIN, OCR "slow even
  for tiny documents on an M1 Mac", Wi-Fi setup needs USB (https://mjtsai.com/blog/2024/07/11/ricoh-scansnap-ix1600);
  crashes mid-scan, background processes without Quit, profiles broken on upgrade, no fan-out to two
  destinations, file naming frustration; but light at idle (~100 MB RAM)
  (https://talk.macpowerusers.com/t/does-anyone-use-scansnap-home-software/8582?page=4); fewer settings than
  ScanSnap Manager (https://tidbits.com/2020/07/27/surprise-fujitsu-releases-64-bit-scansnap-manager-for-older-scanners/).
  The ScanSnap site lists the iX1600 among discontinued models **(uncertain)**.

#### PaperStream IP, Capture, Capture Pro, ClickScan (PFU, fi/SP series)

Sources: Capture https://www.pfu.ricoh.com/global/scanners/fi/paperstreamcapture/index.html; EMEA page
https://www.pfu-emea.ricoh.com/en-gb/software/paperstream/ps-capture/; change history
https://www.pfu.ricoh.com/global/scanners/fi/dl/update/history/psc-change.pdf; PaperStream IP
https://www.pfu.ricoh.com/global/scanners/fi/psip/index.html; fi-7700S datasheet
https://origin.pfultd.com/downloads/IMAGE/catalog/fi_7700S_Datasheet_202501.pdf; ClickScan
https://www.pfu.ricoh.com/global/scanners/fi/pscs/; Capture Pro price (Japan)
https://www.pfu.ricoh.com/fi/software/capture-pro/price.html; iDTC parameters
https://docshield.tungstenautomation.com/RSI/en_US/6.0.3-ot6i0gq5uj/help/INI/RSI_INI_help/EILOCAL/c_iDTC_PaperStream_IP_settings_in_SCSIOptions_section_of_Eilocal.ini.html.

- **Platforms**: Windows 11/10 and Server 2016-2025; PaperStream IP = TWAIN/TWAIN x64/ISIS driver; fi scanners
  also have WIA and a SANE driver for Linux with fewer functions (IP page, datasheet). Not for ScanSnap.
- **Price**: Capture free with fi scanners; Capture Pro ¥38,500 incl. tax per year, Pro Premium ¥165,000 per
  year (Japan price page); US from $329.99/year **(snippet, uncertain)**. ClickScan free, 32-bit, Windows only.
- **Standout: image processing** (datasheet, IP page): automatic colour detection, blank page detection,
  multi-image output (colour and B&W from one scan), adaptive thresholds (iDTC, Advanced DTC, SDTC), error
  diffusion, dither, de-screen, dropout colour, hole-punch removal, index-tab cropping, split image, divide long
  page, deskew, edge correction, vertical streak reduction, cleanup of reversed type, halftone, stamps and
  background patterns. iDTC exposes Variance, FadeCompensation, CharWidth, NoiseRemovalSensitivity,
  PatternRemoval, BGThreshold (Tungsten doc). "OCR Optimization Assistant" analyses a page and proposes a
  B&W profile (IP page, https://fi-faq.pfu.ricoh.com/hc/en-us/articles/25134446756633).
- **Standout: batch separation** (Capture page, EMEA page, change history): by barcode (1D/2D), patch code,
  blank page, page count, zonal OCR, form layout ("Specific Form", since 5.1.0 also by text); up to 20 index
  fields; index files XML/CSV/TXT; metadata as PDF keywords; naming from counters, metadata, an "optional
  string entered before scanning".
- **Quality control**: Image Check with colour flags (red multifeed, black blank, yellow AIQC issue);
  **Assisted Scan** lets the operator pick the best of several processed variants (Capture page, EMEA page).
- **OCR**: ABBYY FineReader Engine 11 plus PFU's FJOCR (change history); per-field confidence thresholds
  (6.0.0); handwritten block letters in Capture Pro (6 languages).
- **PDF**: PDF, searchable PDF, PDF/A-1b/2b/2u/3b/3u (since 5.1.0), Office, TIFF, JPEG2000, PNG (EMEA page,
  change history). MRC not documented **(uncertain)**.
- **Destinations**: folder, network folder, SharePoint (Online via OAuth since 6.0.0), FTP/SFTP/FTPS, mail,
  print, other app; cloud only with the paid Connector Option (Capture page). ClickScan: right-click a folder
  in Explorer and scan into it (ClickScan page).
- **Weaknesses**: Windows only, cloud behind a paid option, Pro subscription only (Capture page, price page);
  few independent reviews found.

#### Epson ScanSmart and Document Capture Pro

Sources: https://epson.com/ScanSmart; ES-580W
https://epson.com/For-Home/Scanners/Document-Scanners/WorkForce-ES-580W-Wireless-Duplex-Touch-Desktop-Document-Scanner/p/B11B258201;
Accounting Edition https://epson.com/Accessories/Scanner-Accessories/Epson-ScanSmart-Software-Accounting-Edition-Upgrade-License/p/ESSAE0001;
Document Capture Pro https://epson.eu/dcp; Epson Scan 2
https://files.support.epson.com/docid/cpd3/cpd39381/source/scanners/source/scanning_software/reference/image_adjustments_office.html.

- **Platforms/price**: ScanSmart for Windows and Mac, free with Epson scanners; Accounting Edition $99.99
  one-time (US/Canada) exporting to QuickBooks, Quicken, TurboTax. Document Capture Pro free (Windows 7-11 and
  Server), Mac gets the simpler Document Capture.
- **Standout**: ScanSmart "suggests filenames based on key text within the document" (ScanSmart page).
  Document Capture Pro: 30 one-touch job profiles; separation by patch code, barcode, blank page, zonal OCR,
  fixed page; names from barcode or zonal OCR; destinations FTP, **WebDAV**, SharePoint Online, OneDrive,
  OneNote, Dropbox, Google Drive, email, monitored folders (DCP page).
- **Workflow**: scan, preview, rotate/delete/reorder, then Save, Email, Upload or Office (ScanSmart page).
- **Image/OCR/PDF**: auto crop, blank skip, background removal, dirt detection, deskew (ES-580W page); text
  enhancement, punch-hole removal, edge fill, Image Type Auto (Epson Scan 2); Kofax OCR engine (ScanSmart
  page); PDF/A in DCP. ES-580W also scans to USB stick without a PC.
- **Weaknesses**: user reviews mention connection problems
  (https://www.bestbuy.com/site/reviews/-/6442937?page=24, anecdotal).

#### Brother iPrint&Scan and ControlCenter4

Sources: https://www.brother.co.za/en/contents/iprintscan-desktop-software; ADS-1800W https://brother.ca/en/p/ADS1800W;
CC4 help https://support.brother.com/g/s/id/htmldoc/mfc/cv_mfcl2750dw/use/html/GUID-E1C4CC84-BFD0-403F-A3BB-4FB7B319BF43_84.html.

- Windows and macOS (App Store), free; Brother scanners also have TWAIN, WIA and **SANE** drivers (ADS-1800W).
- One-touch "workflows" on a dashboard, each with format and destination; "Machine Scan Settings" edits what
  the scanner's own buttons do (iPrint&Scan page).
- Remove background colour, skip blank page, auto deskew, OCR to searchable PDF (CC4 help); bundles Kofax
  PaperPort 14SE, Power PDF and Presto! BizCard (ADS-1800W).
- PCMag calls the interface "simple and uncluttered"
  (https://tech.yahoo.com/computing/articles/brother-ads-1800w-225120623.html (snippet)). ControlCenter4 is
  described as outdated (https://www.copytechnet.com/forum/technical-forums/fax-printer-technical-discussion/brother/1619033-brother-mfc-l5850dw-scan-app-cc4-stopped-working,
  anecdotal). No auto naming or document types found **(uncertain)**.

#### Doxie app

Sources: https://getdoxie.com/apps; https://www.getdoxie.com/product/doxie-q.

- Mac, Windows, iOS; comes with Doxie scanners (Doxie Q2 $199 list **(uncertain: regional store)**).
- Scanners work standalone on battery and sync over their own Wi-Fi, USB or SD card.
- **Standout UX**: "Staple" selected pages into one PDF and unstaple later; "Interleave" merges a fronts stack
  and a backs stack; "AutoStitch" joins overlapping scans of large originals; Auto Adjust (crop, rotation,
  contrast) (apps page).
- ABBYY OCR for searchable multipage PDF; exports JPEG, PDF, PNG to Dropbox, Evernote, OneNote, iCloud Drive.
- Weaknesses: simplex-only 5-sheet feeder (Q2 page); limited customisation
  (https://appleinsider.com/articles/14/05/10/review-doxie-go-battery-powered-portable-scanner-is-a-workhorse).

#### Canon CaptureOnTouch and HP Smart (short)

- Canon "Scan First": scan, then choose format and destination; up to 9-10 jobs on the scanner buttons
  (https://manualsdir.com/manuals/69351/canon-dr-2510m.html?page=46). CaptureOnTouch Pro: separation by
  counter, barcode, patch code, zone OCR, blank page; PDF/A; cloud destinations
  (https://canon-europe.com/business/products/software/captureontouch-pro/specifications (snippet)).
- HP Smart: account login became mandatory to scan in most regions from late 2020; strong backlash
  (HP forum link above (snippet)). A cautionary example.

### 2.2 Independent desktop apps

#### NAPS2 (Not Another PDF Scanner 2)

Sources: https://www.naps2.com/; https://github.com/cyanfish/naps2; changelog
https://github.com/cyanfish/naps2/blob/master/CHANGELOG.md; docs https://www.naps2.com/doc/profile-settings,
https://www.naps2.com/doc/batch-scan, https://www.naps2.com/doc/editing, https://www.naps2.com/doc/ocr,
https://www.naps2.com/doc/settings, https://www.naps2.com/doc/command-line, https://www.naps2.com/sdk,
https://www.naps2.com/doc/scanner-sharing.

- **Platforms/licence**: Windows 7+, macOS 10.15+, Linux (deb, rpm, Flatpak); GPL-2.0+, SDK LGPL-2.1+; free,
  no ads, donations; paid Microsoft Store/Mac App Store builds for automatic updates. 8.6.1 stable, 9.0 beta
  with a new WPF UI on Windows (download page, changelog).
- **Drivers**: WIA, TWAIN, Apple ICA, SANE, eSCL on all platforms (profile settings). Cannot see ScanSnap
  (no TWAIN/WIA driver).
- **Workflow**: profiles (device, source, size, DPI, brightness/contrast, JPEG quality); profile toolbar for
  one-click scans; Auto Save with path placeholders `$(YYYY)…$(nnnn)`, one file per page or per scan, split at
  **Patch-T** sheets on any scanner; Batch Scan modes (single, with prompt, timed) (docs). No content-based
  names (https://www.naps2.com/doc/saving). Barcode/QR splitting is an open request
  (https://sourceforge.net/p/naps2/tickets/478/ (snippet)).
- **Image**: deskew, auto-crop (receipts/photos since 8.5.0), white balance, noise removal, blank pages with
  "white threshold" and "coverage threshold", manual duplex, split/combine pages, B&W threshold, "Edit with…"
  external app, undo/redo (profile settings, editing).
- **OCR**: Tesseract 5.5.4, 100+ languages downloaded on demand, Fast/Best, OCR right after the scan instead
  of at save time (OCR docs). OCR "not as robust as premium tools"
  (https://thedigitalprojectmanager.com/tools/naps2-review/ (snippet), low authority).
- **PDF**: PDF/A-1b, 2b, 3b, 3u; user/owner passwords; metadata; JBIG2 (lossless) for B&W pages and Jpegli
  JPEG since 8.5.0 (~30% smaller); TIFF/JPEG/PNG; email via desktop mail, Gmail or OWA (settings, changelog).
  No MRC.
- **Standout**: NAPS2.Console CLI and NAPS2.Sdk on the same engine; **Scanner Sharing** turns NAPS2 into an
  eSCL server (mDNS, HTTPS) so phones and other PCs can use any local scanner (scanner sharing docs).
- **Weaknesses**: no preview before scanning (driver-dependent,
  https://sourceforge.net/p/naps2/tickets/476/ (snippet)); no cloud or document management; plain UI.

#### VueScan (Hamrick Software)

Sources: https://www.hamrick.com/; iX1600 page https://www.hamrick.com/vuescan/fujitsu_scansnap_ix1600.html;
prices https://www.hamrick.com/purchase-vuescan.html; editions
https://www.hamrick.com/support/frequently-asked-questions/vuescan-options-by-edition.html; output options
https://www.hamrick.com/vuescan/html/vuesc33.htm; OCR update https://www.hamrick.com/vuescan-versions/9.8.35.html;
redesign https://www.hamrick.com/blog/vuescan-redesigned-interface.html.

- **Platforms**: Windows, macOS (Intel/Apple Silicon), Linux. Own built-in drivers for 8,000+ scanners from
  42 manufacturers (home page). iX1600 over USB only; ScanSnap Manager must be closed.
- **Price**: Standard £74.95 / Pro £149.95 one-time (one year of updates) or subscription (£29.95 / £59.95 a
  year); USD about $99.95 / $199.95 **(snippet)**. Trial without time limit but with watermark. Multi-page
  and searchable PDF and feeder support need a paid edition (prices page, editions page,
  https://www.hamrick.com/paperport-alternative.html).
- **Standout**: driver independence and longevity (old scanners keep working); film/photo tools (infrared
  dust removal, IT8 calibration, raw output) in Pro.
- **Documents**: auto deskew, blank page removal, receipt/card crop, hole-punch removal (home page); auto file
  name "@.pdf" (date + serial), "+" for next free number; new PDF at a blank separator page; CCITT G4 for B&W,
  JPEG for colour; OCR text as TXT/RTF (output options). No PDF/A, JBIG2, MRC or password documented
  **(uncertain: absent or undocumented)**.
- **OCR**: Tesseract 5 since 9.8.35 (July 2024), 34 languages.
- **UX**: 2026-11-13 redesign adds "Guide Me" wizard, Recent Scans tray with thumbnails, OCR text window,
  dark mode (redesign blog).
- **Weaknesses**: "not intuitive", "feels dated", overwhelming options
  (https://fstoppers.com/film/fstoppers-reviews-vuescan-9-scanning-software-183146 (snippet)); "isn't a
  document organizer" by Hamrick's own words (PaperPort page).

#### ExactScan / ExactScan Pro (ExactCODE)

Sources: https://exactscan.com/; https://exactco.de/store.shtml.

- macOS 11-26; €70 / Pro €100 / Enterprise €250; two years of free updates. Windows mentioned in the header
  but no Windows edition in the store **(uncertain)**.
- 500+ built-in drivers plus TWAIN and ImageCapture; iX1600 support not confirmed **(uncertain)**.
- "Profile and button manager", one-click scan to searchable PDF, auto-crop, deskew, B&W optimisation, blank
  page detection; Pro: OCR in ~25 languages with auto rotation, automatic colour detection, content-based
  deskew, batch processing; **1D barcodes for file naming and batch splitting** (Pro), 2D codes and PDF/A-1b
  only in Enterprise; AppleScript for destinations (exactscan.com).

#### gscan2pdf and its successor scantpaper (Linux)

Sources: https://gscan2pdf.sourceforge.net/; https://manpages.debian.org/unstable/gscan2pdf/gscan2pdf.1p.en.html;
https://github.com/carygravel/scantpaper.

- gscan2pdf (Perl/GTK3, GPL-2) is discontinued; scantpaper (Python/GTK4, GPL-3) replaces it.
- SANE scanning; unpaper, threshold, unsharp mask, crop, rotate; **user-defined tools per page** with
  `%i/%o/%r` placeholders; OCR via Tesseract, Cuneiform, GOCR; output PDF, DjVu, TIFF, PNG, JPEG; scantpaper
  adds OCRmyPDF (searchable PDF/A), hOCR export and **crash session recovery**.
- Weakness: duplex "kinda glitchy" (https://discourse.ubuntu.com/t/scanner-app-for-duplex-adf-and-photo-scans/53093).

#### GNOME Document Scanner (Simple Scan)

Sources: https://apps.gnome.org/SimpleScan/; https://help.gnome.org/users/simple-scan/stable/;
https://github.com/GNOME/simple-scan.

- Linux (Flathub), GPL-3+, GTK4/libadwaita, SANE; version 50.0 (2026-04).
- **Standout**: extreme simplicity; several pages automatically become one PDF; crop, rotate, reorder, email.
- **Weaknesses**: no OCR (long-standing wishlist, https://bugs.launchpad.net/bugs/483391 (snippet)); no
  saved profiles; duplex fails on some feeders; manual duplex requested
  (https://gitlab.gnome.org/GNOME/simple-scan/-/issues/44 (snippet)).

#### KDE Skanpage and Skanlite

Sources: https://apps.kde.org/skanpage/; https://invent.kde.org/utilities/skanpage; https://apps.kde.org/skanlite/.

- Skanpage (GPL-2+, 26.12.0): multi-page documents, reorder/rotate/delete, searchable PDF via Tesseract,
  import images/PDFs. Missing (open bugs): crop after scan, deskew, presets, PDF compression settings
  (https://bugs.kde.org/show_bug.cgi?id=450123, https://bugs.kde.org/show_bug.cgi?id=499013,
  https://bugs.kde.org/show_bug.cgi?id=513756, all (snippet)). Users want "Scan both sides" instead of
  "ADF Duplex" (https://bugs.kde.org/show_bug.cgi?id=482231 (snippet)).
- Skanlite: flatbed-focused, preview with multiple selections, save straight to a folder with automatic
  names; no OCR, no multi-page PDF.

### 2.3 OCR suites

#### ABBYY FineReader PDF

Sources: prices https://pdf.abbyy.com/pricing/; specifications https://pdf.abbyy.com/specifications/; scan
options http://help.abbyy.com/en-us/finereader/16/user_guide/scanoptions/; PDF settings
http://help.abbyy.com/en-us/finereader/16/user_guide/pdf_settings/; Hot Folder
http://help.abbyy.com/en-us/finereader/16/user_guide/hotfolder/; MRC explanation
https://support.abbyy.com/hc/en-us/articles/360016544840-How-highly-compressed-MRC-PDF-export-works-in-FineReader-Engine-12.

- **Platforms/price**: Windows 10/11 x64 and macOS; subscription only: Standard (Win) $99/year, Corporate
  $165/year, Mac $69/year; Hot Folder and Compare only in Corporate, Hot Folder capped at 5,000 pages/month
  (pricing page, https://support.abbyy.com/hc/en-us/articles/4412929783315).
- **Scanners**: TWAIN/WIA, "does not guarantee full compatibility" (specifications). No ScanSnap.
- **Standout: OCR** in 198 languages (53 with dictionaries), any combination (specifications). Third in
  TechRadar's 2026 OCR ranking (https://www.techradar.com/news/best-ocr-software).
- **Pre-processing**: split facing pages, orientation, deskew, **straighten text lines**, resolution
  correction, fix inverted colours, convert to B&W, **remove colour marks (stamps, pen)**; for photos: edge
  detection, whiten background, ISO noise, motion blur, trapezoid correction (scan options).
- **Standout: PDF**: PDF/A-1a/1b/2a/2b/2u/3a/3b/3u and PDF/UA; **MRC compression** (needs OCR; text layer
  under the image); **PreciseScan** smooths characters so they stay sharp when zoomed; three text-layer modes;
  tags, bookmarks from headings; AES-128/256 passwords (PDF settings, specifications). MRC segments the page
  and uses a codec per region (e.g. CCITT4 for the B&W text layer), lossy (MRC explanation).
- **Hot Folder**: watches local/network folders, FTP or an Outlook mailbox, on a schedule; per task languages,
  blank page deletion, several outputs per job (e.g. PDF/A plus DOCX) keeping the folder hierarchy; log file;
  runs only while the user is logged on (Hot Folder page).
- **Compare Documents**: compares any two formats incl. a scan against Word, output as Track Changes
  (https://help.abbyy.com/en-us/finereader/16/user_guide/start_compare (snippet)).
- **Weaknesses**: "split facing pages" wrongly splits two-column documents
  (https://support.abbyy.com/hc/en-us/articles/360019150719); tables and poor sources inconsistent; users ask
  for dark mode (https://www.capterra.com/p/65868/ABBYY-FineReader/reviews/,
  https://www.g2.com/products/abbyy-finereader-15/reviews).
- **ScanSnap history**: "ABBYY FineReader for ScanSnap" was bundled for Office conversion and is being ended
  in 2026 (https://www.pfu.ricoh.com/global/scanners/scansnap/dl/win-10-ix1600.html (snippet); update
  history 3.6.0, opened).

#### Readiris (IRIS / Canon)

Sources: https://irislink.com/eshop/ReadirisCorporate17; https://www.techradar.com/news/best-ocr-software.

- Windows (Mac in the shop selector); Readiris Corporate 17 €199 one-time; newer "Readiris PDF" Essential/Elite
  about $69-149 one-time **(uncertain: third-party prices)**.
- 138 OCR languages; watched folders; separation by barcode or separator; SharePoint and Therefore
  destinations; PDF/A (Corporate 17 page); cloud export to Google Drive, OneDrive, Box, Dropbox **(snippet)**.
- **iHQC** "hyper-compression", PDFs "up to 50 times smaller", documented for v14-17
  (https://www.irislink.com/Documents/Image/aa-products/readiris/v14/pdf/Readiris14.pdf); not confirmed for
  current versions **(uncertain)**.
- TechRadar 2026: "best cheap" thanks to the one-time fee. Weaknesses: poor results on complex scans, high
  memory use (https://www.capterra.com/p/177869/Readiris-17/reviews/).

### 2.4 Mobile and OS scanning

#### Adobe Scan and Acrobat

Sources: https://www.adobe.com/devnet-docs/adobescan/android/en/scan.html;
https://helpx.adobe.com/acrobat/desktop/create-documents/scan-documents-to-pdfs/scanned-pdf-settings.html (snippet).

- Adobe Scan (iOS/Android): auto capture with live edge detection; modes Document, Whiteboard, **Book (splits
  a two-page capture)**, ID card (front then back), Business card (add to contacts); QR codes read in Document
  mode; AI "Straighten" for curved pages; filters Original, Auto-color, Light text, Grayscale, Whiteboard;
  cleanup eraser (Android help). OCR in English plus 18 languages. Office export, compress, password behind the
  subscription. Free page limits differ between sources **(uncertain)**.
- Acrobat desktop: Scan to PDF with "Autodetect Color Mode"; Optimize: **Adaptive Compression** (MRC-like),
  descreen, background removal, text sharpening, deskew (Acrobat help (snippet)). Background removal on High
  can leave shadows or damage charts
  (https://community.adobe.com/questions-9/enhance-scanned-document-leaves-a-shadow-breaks-charts-and-images-1266676).
- TechRadar 2026 ranks Adobe best overall OCR but "more expensive than most"
  (https://www.techradar.com/news/best-ocr-software).

#### Microsoft Lens, OneDrive scanner, Windows Scan

- **Lens is retired**: retirement from 2026-01-09, gone from stores 2026-02-09, scanning stopped 2026-03-09;
  replacement OneDrive "does not support saving scans locally"
  (https://support.microsoft.com/en-gb/topic/retirement-of-microsoft-lens-fc965de7-499d-4d38-aeae-f6e48271652d).
  Windows Central: "still can't save scans locally"
  (https://www.windowscentral.com/software-apps/microsoft-lens-is-dead-microsoft-wants-you-on-onedrive-but-it-doesnt-let-you-save-scans-locally).
- Lens had modes Whiteboard, Document, Business Card, Photo and exported to OneNote, Word, PowerPoint, PDF
  (https://support.microsoft.com/en-us/lens/microsoft-lens-for-android).
- Windows Scan app: JPEG, PNG, TIFF, BMP only, no OCR and no PDF in the official list
  (https://support.microsoft.com/en-us/help/14088).

#### Apple: Image Capture, Continuity Camera, Notes, Preview

- Image Capture: feeder/flatbed, duplex, "Scan To" folder or app, Text/B&W/Color, "Detect Separate Images",
  OCR and "Combine into one file" for PDF (https://support.apple.com/HT204790). "Detect separate items"
  unreliable for photos (https://discussions.apple.com/thread/251762611).
- Driverless scanning via eSCL/AirScan (mDNS `_uscan._tcp`) (https://wiki.debian.org/eSCL); vendor ICA
  drivers otherwise, with frequent breakage reports (https://discussions.apple.com/thread/256206684).
- **Continuity Camera**: "Insert from iPhone > Scan Documents" puts a scanned PDF straight into the open
  Mac document (https://support.apple.com/102332).
- Notes scanner auto-captures on edge detection, filters Color/Grayscale/B&W/Photo
  (https://support.apple.com/guide/iphone/scan-text-and-documents-iph653f28965/ios). Preview "Embed Text"
  adds OCR to image PDFs (https://support.apple.com/guide/preview/prvw1ddb1cdf/mac).

#### Genius Scan, Scanner Pro, Google Drive, SDKs

- **Genius Scan** (iOS/Android): Basic free and unlimited; Ultra $39.99/year adds OCR, cloud export, sync
  (https://thegrizzlylabs.com/genius-scan/pricing). **Smart Document Renaming** suggests names from content,
  plus templates (date, location, prompt); rule-based auto-export to Dropbox, Google Drive, OneDrive,
  **WebDAV, FTP, Nextcloud, ownCloud, Synology**; on-device processing; PDF encryption (pricing page). Filters
  incl. **Auto Filter that also picks soft/strong strength**, live preview, "Dark Background" filter,
  curvature correction, text sharpening (https://blog.thegrizzlylabs.com/2025/01/Genius-Scan-7.24-new-filters.html).
  SDK: PDF/A-1b, 100+ OCR languages on device (https://geniusscansdk.com/features).
- **Scanner Pro** (Readdle, iOS): edges, perspective, shadow removal, OCR in 25+ languages; smart filters by
  type (receipts, IDs, cards); **Auto Name** from content; user-built workflows that rename and upload
  (https://apps.apple.com/us/app/id333710667).
- **Google Drive scanner**: auto capture and ML title suggestions since Nov 2023
  (https://workspaceupdates.googleblog.com/2023/11/updates-to-google-drive-scanner-on-android-and-ios.html);
  duplicate page detection and "best frame" in testing **(uncertain)**
  (https://www.androidauthority.com/google-drive-scanner-ui-upgrade-3672777/).
- **ML Kit Document Scanner** (Android): drop-in on-device flow with auto capture, edges, rotation, stain and
  finger removal (https://developers.google.com/ml-kit/vision/doc-scanner).
- **Scanbot SDK** (now Apryse): **Document Quality Analyzer** rates each scan from "very poor" to "excellent"
  and forces a retake below a threshold (https://apryse.com/products/document-scanner-sdk).

### 2.5 Archive capture: Paperless-ngx and document managers

Sources: configuration https://raw.githubusercontent.com/paperless-ngx/paperless-ngx/main/docs/configuration.md;
advanced usage https://raw.githubusercontent.com/paperless-ngx/paperless-ngx/main/docs/advanced_usage.md;
usage https://raw.githubusercontent.com/paperless-ngx/paperless-ngx/main/docs/usage.md; API
https://raw.githubusercontent.com/paperless-ngx/paperless-ngx/main/docs/api.md; releases
https://github.com/paperless-ngx/paperless-ngx/releases/latest; related projects
https://github.com/paperless-ngx/paperless-ngx/wiki/Related-Projects.

- Self-hosted, open source (GPL-3.0, https://github.com/paperless-ngx/paperless-ngx). Latest 3.6.0 adds "OCR
  Templates" (releases page).
- **Consume folder**: inotify or polling (for NFS/SMB); subfolders as tags; double-sided collation (odd pages,
  then even pages reversed, merged; 30-minute timeout); duplicate deletion; pre/post-consume scripts
  (configuration, advanced usage).
- **Barcodes**: separator "PATCHT" (page dropped or kept), **ASN barcodes** set the archive serial number and
  start a new document, **tag barcodes** via regex (`TAG:…`); EAN/UPC, Code128/39/93, QR, DataMatrix, Aztec,
  PDF417 (configuration).
- **OCR**: OCRmyPDF/Tesseract; output PDF/A by default (pdfa, pdfa-1/2/3); deskew and rotate pages on by
  default; optional remote OCR via Azure Document Intelligence (configuration, usage).
- **OCR Templates (3.6)**: draw zones once on a sample; each zone fills a custom field, title, ASN or date,
  with date parsing, validation regex and a Test button (usage).
- **Classification**: matching None/Any/All/Exact/Regex/Fuzzy/Auto (neural net); filename templates with
  Jinja; workflows with triggers and actions incl. webhooks and "Apply AI Suggestions" (advanced usage, usage).
- **API**: `POST /api/documents/post_document/` with title, created, correspondent, document_type, tags, ASN,
  custom_fields; returns a task UUID to poll; token auth (API doc).
- **Capture apps**: Swift Paperless (iOS), Paperparrot (Mac/iOS, network scanners), Paperless Mobile
  (Android), QuickScan (iOS), ScanToPaperless (Android), Scan to Paperless and Paperless-Scanner (desktop),
  and **ix500-netscan** (ScanSnap iX500 over Wi-Fi into the consume folder, Docker)
  (related projects page; https://github.com/dasmaddin/ix500-netscan).
- Other DMS: DEVONthink 4 (Mac, $99-499) suggests categories/tags with cloud or local LLMs
  (https://www.devontechnologies.com/apps/devonthink); docspell (AGPL) suggests correspondent, tags and dates
  (https://raw.githubusercontent.com/eikek/docspell/master/README.md); Paperwork (Linux/Windows) learns labels
  from OCR text with a Bayesian classifier and keeps plain files in one folder (https://openpaper.work/,
  https://lwn.net/Articles/678207/ (snippet)).

### 2.6 Building blocks and helpers

- **OCRmyPDF** (MPL-2.0): PDF/A-2b by default, `--deskew`, `--rotate-pages`, cleaning; optimisation -O1
  (lossless, JBIG2, CCITT G4) to -O3 (lossy, pngquant); own limits: no handwriting, weak multi-column order
  (https://github.com/ocrmypdf/OCRmyPDF, https://ocrmypdf.readthedocs.io/en/latest/optimizer.html,
  https://ocrmypdf.readthedocs.io/en/latest/introduction.html).
- **unpaper** (GPL-2): dark edge removal, deskew, rotation detection (https://github.com/unpaper/unpaper).
- **Scan Tailor Advanced** (GPL-3): split spreads, content selection, dewarping, Sauvola/Wolf binarisation,
  foreground/background splitting for MRC-like output (https://github.com/4lex4/scantailor-advanced).
- **scanservjs**: web UI for SANE with collation, filters, API docs, Docker (https://github.com/sbs20/scanservjs).
- **scanbd / insaned**: Linux button daemons; scanbd locks the scanner while polling and proxies saned
  (https://manpages.ubuntu.com/manpages/noble/man8/scanbd.8.html (snippet), https://github.com/abusenius/insaned (snippet)).
- **Open-source ScanSnap Wi-Fi projects** (details in `scanners-scansnap-wifi.md`): scansnack (iX1500/iX500
  protocol, https://github.com/elte0/scansnack), panelbeater (iX1500,
  https://github.com/appositeit/panelbeater), ix1300-wifi (https://github.com/zer0pwned/ix1300-wifi),
  ix500-netscan (above). None is a desktop app with page review, OCR and installer.

- **Update 2026-12-18 (GitHub search "scansnap", "ix1600")**: new or newly found Wi-Fi projects, all young
  and with few stars:
  - jerosch/scansnap-gui (Python, created 2026-12-02, no licence file): Linux daemon + GUI for the iX1600
    over Wi-Fi on top of panelbeater; Scan button, profiles (folder, duplex, dpi), crop/straighten, blank
    backs, tone, Tesseract OCR, name `YYYY-MM-DD_<first text line>.pdf`. Linux only, no installer, one
    panel profile (https://github.com/jerosch/scansnap-gui).
  - panelbeater issue #23: two iX1600 owners got host-driven scans working, the panel/button path partly
    (https://github.com/appositeit/panelbeater/issues/23).
  - thecodinglab/snapctl (MIT, 2026-12-15): CLI for the **iX2500** over Wi-Fi (UDP discovery, JSON over
    pinned HTTPS, pairing on the panel), Linux/Nix; protocol in docs/protocol.md
    (https://github.com/thecodinglab/snapctl).
  - P4suta/scansnap-vens (Rust, Apache-2.0/MIT, 2026-11-18): iX1300 as an eSCL scanner
    (https://github.com/P4suta/scansnap-vens).
  - thomergil/open-scansnap (MIT, macOS): SANE fujitsu backend + iX500 Wi-Fi; iX1600 unconfirmed
    (https://github.com/thomergil/open-scansnap).
  - DENRI1994/scansnap-home-docker (MIT): the vendor's ScanSnap Home under Wine in Docker with a noVNC web UI
    (https://github.com/DENRI1994/scansnap-home-docker).
  - midshipmanorg/scansnap-ix1600-protocol (ssNR spec + Python CLI for the iX1600) appeared in search results
    but answers 404 on 2026-12-18.

---

## 3. Feature matrix

Legend: **Y** yes, **P** partly / with limits / paid tier, **N** no, **?** not found in the sources (may exist),
**–** not applicable. Each cell summarises the profile above, where the source is cited.

Columns: SSH ScanSnap Home · PSC PaperStream Capture + IP · EPS Epson ScanSmart + Document Capture Pro ·
BRO Brother iPrint&Scan · DOX Doxie · NAPS NAPS2 · VUE VueScan · EXS ExactScan Pro · ABY ABBYY FineReader PDF ·
RIR Readiris · GSC gscan2pdf/scantpaper · SSC GNOME Simple Scan · SKP Skanpage · ADB Adobe Scan + Acrobat ·
APL Apple Image Capture / Continuity · PNG Paperless-ngx (capture) · GEN Genius Scan · **ONX Lectoscan today**

| Capability | SSH | PSC | EPS | BRO | DOX | NAPS | VUE | EXS | ABY | RIR | GSC | SSC | SKP | ADB | APL | PNG | GEN | **ONX** |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Platforms | W M + mobile | W | W M | W M | W M iOS | W M L | W M L | M (W?) | W M | W (M) | L | L | L | mobile (+W M) | M iOS | server | mobile | **W L** |
| Cost | free w/ HW | free / Pro sub | free / $99.99 add-on (Accounting Edition) | free w/ HW | free w/ HW | free | paid | paid | sub | paid | free | free | free | freemium | free | free | freemium | **free** |
| Open source | N | N | N | N | N | Y | N | N | N | N | Y | Y | Y | N | N | Y | N | **Y** |
| iX1600 over Wi-Fi | Y | N | N | N | N | N | N (USB) | ? | N | N | N | N | N | – | N | N | – | **Y** |
| Device Scan button starts PC workflow | Y | Y | Y | Y | P | ? | ? | Y | N | ? | N | N | N | – | N | – | – | **Y** |
| Several saved profiles | Y | Y | Y | Y | N | Y | P | Y | P | ? | N | N | N | P | N | – | P | **P** |
| Profiles on the device's own panel/buttons | Y | Y | Y | Y | N | N | N | ? | N | N | N | N | N | – | N | – | – | **P** (one) |
| Choose destination after scanning | Y | P | Y | ? | Y | Y | N | ? | Y | ? | Y | Y | Y | Y | P | – | Y | **P** |
| Automatic document type detection | Y | P (form) | N | N | N | N | N | N | N | N | N | N | N | P (manual modes) | N | P (after capture) | P (auto filter) | **N** |
| Content-based file name | Y | P (barcode/zone) | Y | N? | N | N | N | P (barcode) | N | N | N | N | N | N | N | P (rules/AI) | Y | **N** |
| Template file name (date, counter) | Y | Y | Y | ? | ? | Y | Y | ? | P | ? | Y | N | ? | P | Y | Y | Y | **Y** |
| Business card / receipt extraction | Y | P (zones) | P (receipts, paid) | P (bundled BizCard) | N | N | N | N | N | N | N | N | N | P (cards) | N | P (zones) | N | **N** |
| Crop + deskew to paper edge | Y | Y | Y | Y | Y | Y | Y | Y | Y | ? | Y | N | N | Y | P | P | Y | **Y** |
| Deskew by text lines | Y | ? | ? | ? | ? | ? | ? | Y | Y | ? | P | N | N | ? | N | P | ? | **N** |
| Auto rotation by text | Y | ? | Y | ? | Y | ? | ? | Y | Y | ? | P | N | N | ? | N | Y | ? | **Y** |
| Blank page removal | Y | Y | Y | Y | N | Y | Y | Y | Y | ? | P | N | N | N | N | N | N | **Y** |
| Automatic colour / grey / B&W per page | Y | Y | Y | ? | N | N | ? | Y | ? | ? | N | N | N | Y (Acrobat) | N | – | Y | **N** |
| Adaptive B&W binarisation | Y | Y (iDTC) | ? | ? | N | P | Y | Y | Y | ? | Y | N | N | Y | P | – | Y | **N** |
| Background / bleed-through removal | Y | Y | Y | Y | N | N | ? | ? | P | ? | P | N | N | Y | N | P | ? | **N** |
| Hole-punch removal | N | Y | Y | N | N | N | Y | ? | N | ? | N | N | N | N | N | N | N | **N** |
| Multifeed detection reported | Y | Y | ? | ? | N | – | – | ? | – | – | – | – | – | – | – | – | – | **N** |
| Quality flags in the review | N | Y (AIQC) | N | N | N | N | N | N | N | N | N | N | N | N | N | N | P | **P** (blank) |
| Page review and editing (reorder, rotate, delete) | Y | Y | Y | ? | Y | Y | P | ? | Y | Y | Y | Y | Y | Y | P | N | Y | **P** |
| Front/back merge (folded A3) or interleave | Y | ? | ? | ? | Y | Y | N | ? | N | ? | ? | N | N | P (book split) | N | Y (collate) | N | **N** |
| Local OCR, searchable PDF | Y | Y | Y | Y | Y | Y | P (paid) | Y | Y | Y | Y | N | Y | P (cloud) | Y | Y | P (paid) | **Y** |
| OCR engine | own | ABBYY FRE 11 | Kofax | ? | ABBYY | Tesseract 5.5 | Tesseract 5 | own? | ABBYY | IRIS | Tesseract & co | – | Tesseract | Adobe | Apple | Tesseract | own | **Windows OCR / Tesseract** |
| OCR languages (approx.) | ~27 | ? | ~40 (DCP licence) | ? | ? | 100+ | 34 | ~25 | 198 | 138 | Tesseract | – | Tesseract | 19 | ? | Tesseract | 100+ (SDK) | **OS / Tesseract** |
| PDF/A | P (1b, Win) | Y (1b-3u) | Y (DCP) | ? | ? | Y (1b-3u) | N? | P (Enterprise) | Y (1a-3u, UA) | Y | P | N | N | ? | N | Y (default) | ? | **Y** (2b, default) |
| MRC / high-compression PDF | P? | N? | ? | ? | ? | N | N | ? | Y | Y (iHQC) | N | N | N | Y | N | N | ? | **N** |
| JBIG2 / CCITT for B&W | P (MMR) | ? | ? | ? | ? | Y | Y (G4) | ? | Y | ? | ? | N | N | ? | ? | Y | ? | **N** |
| PDF password | Y | Y | ? | ? | ? | Y | N? | ? | Y | ? | N | N | N | P (paid) | N | – | Y | **Y** (AES-256) |
| Split output (per page / n pages) | Y | Y | Y | ? | P (staple) | Y | P | Y | Y | Y | ? | N | N | ? | N | – | ? | **N** |
| Separator sheets (blank, patch, barcode) | N | Y | Y | N | N | P (Patch-T) | P (blank) | Y (barcode) | N | Y | N | N | N | N | N | Y | N | **N** |
| Zonal OCR / data capture | P | Y | Y | N | N | N | N | N | P (templates) | ? | N | N | N | N | N | Y (3.6) | N | **N** |
| Office output (DOCX etc.) | Y | Y | Y | P | N | N | N | P (RTF) | Y | Y | N | N | N | P (paid) | N | N | N | **N** |
| Cloud / WebDAV / network destinations | Y | P (paid) | Y | Y | Y | P (email) | N | ? | P | Y | N | P (email) | P (share) | Y | P | – | Y | **P** (folder/share) |
| Paperless-ngx upload | N | N | N | N | N | N | N | N | N | N | N | N | N | N | N | – | P (WebDAV) | **N** |
| Watched / hot folder | N | N | Y | N | N | N | N | N | Y (Corp.) | Y | N | N | N | N | N | Y | N | **N** |
| Command line / API | N | N | P (API export) | N | N | Y (CLI + SDK) | N | P (AppleScript) | N | N | N | N | P | N | N | Y (REST) | N | **P** (CLI) |
| Works without account or cloud | Y | Y | Y | Y | Y | Y | Y | Y | P (activation) | Y | Y | Y | Y | N | Y | Y | Y | **Y** |
| Library / full-text search | Y | N | N | N | N | N | N | N | N | N | N | N | N | Y (cloud) | N | Y | Y | **N** (OS search) |
| Settings backup / move to new PC | P | ? | ? | ? | ? | ? | ? | ? | P (.hft tasks) | ? | ? | N | N | – | – | Y | Y (sync) | **Y** |

Notes on the matrix:

- ScanSnap Home's "Device Scan button" and "panel profiles" work only with ScanSnap Home or ScanSnap Cloud;
  Lectoscan is the only third-party software that uses them (one profile so far).
- PaperStream's "PSC" column needs fi/SP scanners; it can never drive a ScanSnap.
- Mobile apps (Adobe Scan, Genius Scan) use the phone camera; their "scanner" column entries are about the
  capture flow, not document scanners.

---

## 4. Best-in-class ideas worth copying or beating

Ordered roughly by value for Lectoscan's users (letters, receipts, business cards into a folder or NAS).
"Lectoscan angle" says how to match or beat it.

| # | Idea | Best at it | Source | Lectoscan angle |
| --- | --- | --- | --- | --- |
| 1 | Automatic document type (document, receipt, business card, photo), each with its own settings and destination, from one button press | ScanSnap Home / ScanSnap Cloud | http://www.pfu.ricoh.com/global/scanners/scansnap/sshome/ | Do it locally with paper size + OCR text; show the detected type with a one-click override before saving |
| 2 | Content-based file name (document date + title), learning from corrections | ScanSnap Home; Genius Scan "Smart Document Renaming"; Scanner Pro "Auto Name"; Epson ScanSmart | https://thegrizzlylabs.com/genius-scan/pricing | Show the suggestion in the name field, editable; learn sender/keyword → name rules locally; use PFU's failure list as test cases |
| 3 | Separator sheets: Patch-T, blank page, barcode/QR that splits a stack and sets name, tags or folder | PaperStream Capture; Paperless-ngx (ASN and tag barcodes); ExactScan Pro | https://raw.githubusercontent.com/paperless-ngx/paperless-ngx/main/docs/advanced_usage.md | Print-your-own QR separator sheets from Lectoscan that carry a profile, folder or name; keep Paperless-compatible PATCHT/ASN |
| 4 | Small searchable colour PDFs with MRC, sharp text when zoomed | ABBYY FineReader (MRC + PreciseScan); Readiris iHQC; Acrobat Adaptive Compression | http://help.abbyy.com/en-us/finereader/16/user_guide/pdf_settings/ | First open-source scanner app with MRC (text mask JBIG2/CCITT + low-res JPEG background); default for documents |
| 5 | PDF/A in all common levels, plus password | NAPS2 (1b-3u, passwords, free); ABBYY (adds 1a/2a/3a, PDF/UA) | https://www.naps2.com/doc/settings | PDF/A-2b default for archive; ScanSnap Home only has 1b on Windows |
| 6 | Adaptive binarisation and cleanup with few, understandable controls | PaperStream IP (iDTC, hole punch, background pattern removal) | https://origin.pfultd.com/downloads/IMAGE/catalog/fi_7700S_Datasheet_202501.pdf | Auto colour/grey/B&W per page, bleed-through removal, hole-punch removal on the PC |
| 7 | "Assisted Scan": show processed variants side by side, user picks | PaperStream Capture | https://www.pfu.ricoh.com/global/scanners/fi/paperstreamcapture/index.html | In the review, offer 2-3 variants (colour / grey / B&W-MRC) with file size per variant |
| 8 | Quality flags per page in the review grid (multifeed, blank, image problem) | PaperStream Capture AIQC; Scanbot quality analyzer | https://apryse.com/products/document-scanner-sdk | Extend the existing blank-page marking: multifeed (scanner sensor), skew, cut-off edge, too dark |
| 9 | Hot folder with several outputs per job | ABBYY Hot Folder | http://help.abbyy.com/en-us/finereader/16/user_guide/hotfolder/ | "Fan-out": one scan to folder + Paperless + NAS at once (ScanSnap users miss this) |
| 10 | Native Paperless-ngx upload with metadata and task tracking | Paperless-ngx API (no scanner app does it well) | https://raw.githubusercontent.com/paperless-ngx/paperless-ngx/main/docs/api.md | Destination "Paperless-ngx" with title, date, tags, document type from Lectoscan's own recognition |
| 11 | Many destinations incl. WebDAV, Nextcloud, Synology, rule-based auto-export | Genius Scan; Epson Document Capture Pro (WebDAV, monitored folders) | https://epson.eu/dcp | WebDAV/Nextcloud, SMB, email, ntfy/Pushover notification; no vendor cloud |
| 12 | Choose the destination after scanning (Quick Menu, "Scan First") | ScanSnap Home Quick Menu; Canon CaptureOnTouch | https://manualsdir.com/manuals/69351/canon-dr-2510m.html?page=46 | Already close (review window); add destination buttons next to Save |
| 13 | Profiles on the scanner's own panel with icons, privacy mode | ScanSnap iX1600/iX2500 | https://www.pfu.ricoh.com/global/scanners/scansnap/ix2500/ | Write several profiles to the iX1600 panel (protocol work); delete them when Lectoscan unpairs |
| 14 | Staple / unstaple, interleave fronts and backs, merge folded A3 | Doxie; ScanSnap Home 4.0 front/back merge; Paperless collate | https://getdoxie.com/apps | Staple/split in the page strip; merge two pages into one |
| 15 | Business card → vCard/CSV, receipt → CSV | ScanSnap Home; Microsoft Lens (retired) | https://www.pfu.ricoh.com/imaging/downloads/manual/scansnap_help/en/pc/topic/ope_basic_features.html | Local extraction, export vCard/CSV; corrections in the review |
| 16 | Zonal OCR templates: draw a field once per layout, auto-fill on every scan | Paperless-ngx 3.6 OCR Templates; PaperStream Capture | https://raw.githubusercontent.com/paperless-ngx/paperless-ngx/main/docs/usage.md | Optional later: templates for recurring letters (insurer, employer) feeding the file name |
| 17 | CLI and SDK on the same engine as the GUI | NAPS2.Console / NAPS2.Sdk | https://www.naps2.com/doc/command-line | CLI exists; add a 127.0.0.1 API and Home Assistant/MQTT events |
| 18 | Act as an eSCL server so phones/other PCs can scan through the app | NAPS2 Scanner Sharing | https://www.naps2.com/doc/scanner-sharing | Expose the iX1600 as an AirScan/eSCL scanner: iPhone, Mac, Linux, Mopria can use it without ScanSnap software |
| 19 | Beginner wizard plus "recent scans" tray | VueScan "Guide Me" and Recent Scans (2026) | https://www.hamrick.com/blog/vuescan-redesigned-interface.html | Recent scans list (planned); first-run guidance already exists |
| 20 | Run OCR right after the scan, not at save time | NAPS2 | https://www.naps2.com/doc/ocr | Pre-compute OCR during review so Save is instant and names/types are ready |
| 21 | Straighten text lines, remove colour marks, fix inverted colours | ABBYY pre-processing | http://help.abbyy.com/en-us/finereader/16/user_guide/scanoptions/ | Deskew by text lines (planned) |
| 22 | Right-click "scan into this folder" from the file manager | PaperStream ClickScan | https://www.pfu.ricoh.com/global/scanners/fi/pscs/ | Explorer / Nautilus context menu entry |
| 23 | Scan straight into the open document | Apple Continuity Camera | https://support.apple.com/102332 | "Scan to clipboard" or drag the finished PDF out of the window |
| 24 | User-defined post-processing commands per page or document | gscan2pdf/scantpaper (`%i/%o`) | https://manpages.debian.org/unstable/gscan2pdf/gscan2pdf.1p.en.html | "Run program after saving" with placeholders (planned) |
| 25 | Crash recovery of an unsaved batch | scantpaper | https://github.com/carygravel/scantpaper | Keep raw pages on disk until saved; restore after a crash or reboot |

---

## 5. Where Lectoscan can be unique

- **The only iX1600 app on Linux, and the only Wi-Fi one besides ScanSnap Home.** VueScan is USB-only; no
  other app reaches the scanner. With the iX1500/iX1300/iX500 dialects (see `scanners-scansnap-wifi.md`) this
  extends to most network ScanSnaps.
- **ScanSnap Home's smart features without its baggage**: document types, content names, panel profiles and
  Scan button, but no forced library, no account, no cloud, no background processes nobody can quit, and a fast
  local OCR. The criticisms listed in 2.1 are a ready-made checklist.
- **Local-first by principle** at a time when Microsoft (Lens), HP (account) and Raven (shutdown) show the
  risk of cloud scanning. The AI policy already promises that scans never go to AI or cloud services.
- **Open-source quality pipeline nobody has combined yet**: MRC compression + PDF/A + text-line deskew +
  auto colour + bleed-through removal + content naming. NAPS2 has the PDF basics, OCRmyPDF the optimiser, Scan
  Tailor the segmentation, but no app ships all of it with a one-button workflow.
- **Self-hosting integration as a first-class destination**: Paperless-ngx upload with metadata, QR separator
  sheets compatible with Paperless (PATCHT, ASN, TAG), WebDAV/Nextcloud, ntfy/Pushover, Home Assistant/MQTT.
  The Paperless related-projects list has no desktop scanner app that drives a ScanSnap over Wi-Fi.
- **iX1600 as a network scanner for everyone (eSCL server)**: phones, Macs and Linux PCs could scan through
  Lectoscan with their built-in AirScan support, something even ScanSnap Home cannot do.
- **Design**: reviewers call ScanSnap Home "ugly and awkward", VueScan "dated", ABBYY users ask for dark
  mode. A fast, modern AMOLED UI is a visible differentiator.

---

## 6. Best sources

- ScanSnap Home update history (feature timeline, ABBYY removal, iX1600 changes):
  https://www.pfu.ricoh.com/imaging/ss_hist/en/win/index.html
- ScanSnap Home help, detailed settings and PDF options:
  https://www.pfu.ricoh.com/imaging/downloads/manual/scansnap_help/en/pc/topic/ope_screen_advanced_setting.html,
  https://www.pfu.ricoh.com/imaging/downloads/manual/ss_webhelp/en/help/webhelp/topic/ope_screen_advanced_setting_pdf.html
- ScanSnap Home user criticism: https://mjtsai.com/blog/2024/07/11/ricoh-scansnap-ix1600,
  https://talk.macpowerusers.com/t/does-anyone-use-scansnap-home-software/8582?page=4
- PaperStream Capture change history (separation, naming, PDF/A, QC):
  https://www.pfu.ricoh.com/global/scanners/fi/dl/update/history/psc-change.pdf; fi datasheet (image
  processing list): https://origin.pfultd.com/downloads/IMAGE/catalog/fi_7700S_Datasheet_202501.pdf
- NAPS2 documentation (profiles, batch, PDF, CLI, sharing): https://www.naps2.com/doc/profile-settings and
  neighbouring pages; changelog https://github.com/cyanfish/naps2/blob/master/CHANGELOG.md
- ABBYY FineReader 16 user guide (pre-processing, PDF/MRC, Hot Folder):
  http://help.abbyy.com/en-us/finereader/16/user_guide/pdf_settings/
- Paperless-ngx docs (consume, barcodes, OCR, API): https://raw.githubusercontent.com/paperless-ngx/paperless-ngx/main/docs/configuration.md
- OCRmyPDF optimiser (open-source compression reference): https://ocrmypdf.readthedocs.io/en/latest/optimizer.html
- Genius Scan pricing/features (smart naming, destinations): https://thegrizzlylabs.com/genius-scan/pricing
- VueScan iX1600 page (USB only) and 2026 redesign: https://www.hamrick.com/vuescan/fujitsu_scansnap_ix1600.html,
  https://www.hamrick.com/blog/vuescan-redesigned-interface.html
- Microsoft Lens retirement: https://support.microsoft.com/en-gb/topic/retirement-of-microsoft-lens-fc965de7-499d-4d38-aeae-f6e48271652d
- TechRadar best OCR software 2026: https://www.techradar.com/news/best-ocr-software
