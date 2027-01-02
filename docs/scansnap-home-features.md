# ScanSnap Home: feature inventory

Research notes (2026-12-13) for planning Lectoscan. Goal: everything ScanSnap Home (Windows, current
version on this PC) can do with an iX1600, so we can choose what Lectoscan should get.

Everything local was read only: UI string tables of the installed program, element names of
`PfuSsHome.xml`, key names (not values) of the option files. Nothing was run, changed or sent.
No personal values (folders, names, accounts, serial numbers, addresses) appear here.

## Sources

Local (install folder `C:\Program Files (x86)\PFU\ScanSnap\Home\`, string tables read with
`ResourceReader`, English neutral resources; German satellite assemblies in `de\` hold the same keys):

| Tag | File | What it is |
| --- | --- | --- |
| L-Sub | `Pfu.ScanSnap.Home.UI.Sub.dll` | Scan window, profile editor, preferences, setup wizard (~2400 strings) |
| L-Main | `PfuSshMain.exe` | Main window: library, search, content information, menus (~1200 strings) |
| L-Common | `Pfu.ScanSnap.Home.UI.Common.dll` | Shared dialogs (NTP, network credentials, Drag-to options) |
| L-View | `SsView.exe` | ScanSnap Home Viewer (page editing) |
| L-QM | `PfuSshNewQuickMenu.exe` | Quick Menu (choose an app after scanning) |
| L-Tray | `SshTaskTray.exe` | Notification-area icon |
| L-UD | `Pfu.ScanSnap.Home.UI.UserData.dll` | Export/import of the library |
| L-Conv | `Pfu.ScanSnap.Home.Converter.dll` | Data conversion from older PFU programs |
| L-FW | `PfuSsHomeFirmwareVersionInfo.config` | Minimum iX1600 firmware per feature |
| L-Dir | install folder listing | Helper programs and libraries (names only) |
| L-XML | `%APPDATA%\PFU\ScanSnap Home\Managed\Profiles\PfuSsHome.xml` | Profile element names (see `scansnap-home-profiles.md`) |
| L-Cfg | `%APPDATA%\PFU\ScanSnap Home\Configs\PfuSsHomeOption.config` | Option element/attribute names only |

Official web documentation (PFU/Ricoh):

| Tag | URL |
| --- | --- |
| W-Feat | https://www.pfu.ricoh.com/imaging/downloads/manual/scansnap_help/en/pc/topic/ope_basic_features.html?model=iX1600 |
| W-Roller | https://www.pfu.ricoh.com/imaging/downloads/manual/scansnap_help/en/pc/topic/ma_consumable_rollerset.html?model=iX1600 |
| W-Notice | https://www.pfu.ricoh.com/imaging/downloads/manual/scansnap_help/en/pc/topic/ma_notice_check.html?model=iX1600 |
| W-Clean | https://www.pfu.ricoh.com/imaging/downloads/manual/scansnap_help/en/pc/topic/ma_cleaning_daily.html?model=iX1600 |
| W-NWReq | https://www.pfu.ricoh.com/imaging/downloads/manual/scansnap_help/en/pc/topic/ope_basic_networkfolder.html?model=ix1600 |
| W-NWFaq | https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/48773703467033-What-are-the-differences-between-saving-scan-data-through-a-PC-and-directly-to-a-network-folder |
| W-NAS | https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/25057686329113-Can-I-save-images-to-a-network-folder-such-as-NAS |
| W-Power | https://www.pfu.ricoh.com/imaging/downloads/manual/basic/win/en/topics/automatic_power_off.html |
| W-Scan | https://www.pfu.ricoh.com/imaging/downloads/manual/scansnap_help/en/pc/topic/ix1600_ope_scan.html |
| W-Users | https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/13240492967449-How-can-I-use-Display-of-profiles-on-the-touch-panel-of-the-ScanSnap-iX1600-iX1500 |
| W-Spec | https://www.pfu-us.ricoh.com/scansnap/scansnap-ix1600 |

"Lectoscan today" refers to Lectoscan 0.12.0 (2027-01-02) with an iX1600: **yes** = present, **partly** =
present in a smaller form, **no** = missing, **n/a** = does not apply (other model, PFU service).
The list of ScanSnap Home's features is from 2026-12-13; what later versions added is in its
[release notes](https://www.pfu.ricoh.com/imaging/ss_hist/en/win/index.html).

## 1. Scanning and feeding (settings sent to the scanner or chosen per scan)

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Image quality | Automatic, Normal 150, Better 200, Best 300, Excellent 600 dpi (B&W doubles: 300/400/600/1200) | L-Main `DisplayName_ImageQuality_*` | yes, without Automatic: [Ricoh's page](https://www.pfu.ricoh.com/global/scanners/scansnap/ix1600/) says it means 300 dpi for paper with a short side under 105 mm and 200 dpi for the rest, so Lectoscan's usual 300 dpi is never less. More than 300 dpi for small paper would mean scanning every sheet at 600 dpi (10 instead of 40 sheets per minute), as the resolution is sent before the sheet is fed |
| Colour mode | Automatic, Color, Gray, B & W; "Auto: depends on the document type" | L-Sub `TextColorType*`, `TextMixedMode` | yes (always scanned in colour; grey, B&W and the automatic choice per page made on the PC; B&W only in PDFs, JPEG files get grey) |
| Scanning side | Duplex / Simplex | L-Sub `TextScanningSide*` | yes |
| Document size | Automatic detection, A4, A5, A6, B5, B6, Letter, Legal, postcard, business card, custom sizes (50.8–216 × 50.8–360 mm, "Automatic length") | L-Sub `TextPaperSize*`, `TextAddCustomPaper*` | partly (no size is set on the scanner; the page is cut to the paper on the computer) |
| Feed mode | Normal scan (whole stack), Continuous scan (several batches into one file, "Finish/Continue scanning"), Manual scan (one by one), Manual scan with front/back merging | L-Sub `TextMode*`, `ButtonScanConfirm*`, L-XML `Continue` | partly ("Continue scanning" adds stacks until "Finish"; no manual feed) |
| Auto-scan next sheet | During continuous scan, start automatically when the next sheet is inserted | L-Sub `CheckAutoScanIx1300`, L-XML `AutoScan` | yes (per profile: scan as soon as paper is in the feeder) |
| Waiting time before scan | Delay after pressing [Scan] | L-Sub `CheckScanWaitTime` | yes (per profile, up to 30 s, for scans started in the app or by shortcut) |
| Merge both sides | Merges the front and back of a document folded in half into one image (A3 in two passes) | L-Sub `CheckFrontBackMerging`, `TextForceConcatenated*` (merge at top/bottom/left/right edge if automatic merging fails) | partly (two pages can be joined by hand, side by side or one above the other) |
| Carrier sheet | Scan A3/B4/11×17 folded in the carrier sheet and save as one spread, or fragile documents as two images; size auto/A3/B4/11×17 | L-Sub `CarrierSheet*`, L-Dir `Option\SSCarrierSheetOption`, `A4ToA3.dll` | partly (a receipt or torn paper in the sheet is cut out straight; no folded A3) |
| Long page scanning | Documents longer than the scan area (iX1600: up to 3000 mm, 863 mm in some modes, Normal/Better quality only, hold [Scan]) | L-Sub `TextScanningLongPaper`, L-Main `CloudMsgLongPaperError`; W-Spec | no |
| Multifeed detection | None / Check length / Check overlapping (ultrasonic); scanner reports "Document overlapping was detected" | L-Sub `TextMultifeedDetection*`, L-Main `CloudMsgMultiFeed`; W-Spec | partly (overlaps are reported, on the iX1600 with a switch per profile; no choice of the length check) |
| Paper protection | Do not start / stop if a document is fed skewed (ADF only) | L-Sub `CheckPaperProtectionIx1300`, `TextPaperProtection*`, L-XML `PaperProtection` | no |
| Glossy paper notice | Notify when glossy paper is detected | L-Sub `CheckGlossyPaperDetection`, L-XML `CheckGlossyPaper` | no |
| Reduce vertical streaks | Hides streaks caused by dirt on the glass; toast suggests cleaning | L-Sub `CheckReduceStraightLine`, L-Main `ToastNotificationExistVerticalStreaks` | partly (an optional hint that the glass may be dirty; the streaks stay) |
| Dust (glass) detection | Panel notification "glass is dirty", can be switched off | W-Notice | partly (the same hint, judged from the scans) |
| Check image after scanning | Show the image before it is saved | L-Sub `CheckAfterScanningConfirmImageSave`, L-XML `CheckImage` | yes (main window preview) |
| Scan from PC or panel | Start from the scan window or with [Scan] on the touch panel | L-Sub `TooltipStartScan`, W-Scan | yes |
| Temporary scan settings | Change colour/sides/quality/feed for one scan in the scan window, per document type | L-Sub `ScanWindow_TemporarySettings_*`, L-XML `TemporaryScanInfo` | partly (name, folder, text recognition, blank pages and straightening beside the pages; the rest in the profile) |
| Cancel a scan | Cancel during scanning | L-Sub `DuringCancelMessage` | partly (before the first sheet, over USB, with other makers' scanners and when the scanner hangs; over Wi-Fi a stack that runs is read to its end, since the scanner feeds it by itself) |
| Save RAW data | Keep the unedited original image so it can be re-processed | L-Sub `TextSaveRawData`, `TextExplainRawData`, L-Cfg `SaveRawData` | yes (off by default, desktop app) |
| Fluorescent flicker, page turning / timed mode, book spreads | SV600 (overhead) only | L-Sub `CheckFluorescentLamp`, `TextScanBeginSettings*`, `TextScanPaperSpread*` | n/a |

## 2. Image processing (on the PC)

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Deskew (paper) | Corrects a skewed document | L-Sub `CorrectPaperSkew`, L-XML `PaperDeskew` | yes |
| Deskew by text | Straighten by the text lines | L-Sub `TextScanModeOptionAutomaticallyCorrect`, L-XML `Config/Deskew` | yes |
| Crop to paper | Cut to the paper edge (with automatic size) | L-XML `Crop`, `CropComplex`, L-Dir `P2iCrppr.dll` | yes |
| Rotation | Automatic, automatic by face detection (photos), none, 90/180/270 (horizontal/vertical binding for duplex) | L-Sub `TextDirectionTypee*`, L-Dir `OrientationDetectorWithFace` | partly (by the text, by faces on photos, by hand; no fixed rotation) |
| Blank page removal | Leaves out blank pages | L-Sub `TextAutoDeleteBlankPage`, L-XML `BlnkSkip` | yes |
| Reduce bleed-through | Removes text showing through from the back | L-Sub `TextScanModeOptionReduceShowThrough` | partly ("White background" takes away light show-through; dark ink from the back stays) |
| Increase text contrast | Sharper text | L-Sub `TextScanModeOptionClarifyLetters` | yes (optional: sharper, slightly darker text) |
| Thicken colour images | Darker/thicker strokes | L-Sub `TextScanModeOptionDarkenessColor`, L-XML `Thinknes` | partly (the same option) |
| Brightness (B & W) | Threshold for black and white | L-Sub `TextScanModeOptionAdjustDensity` | no |
| Photo corrections | Auto enhancement, fading correction, red-eye correction | L-Sub `TextAutoEnhancement`, `TextFadingCorrection`, `TextRedEyeCorrection`, L-XML `AutoEnhancement` etc. | partly (white balance, contrast, faded colours; no red-eye correction) |
| Compression rate | Five steps from low to high; "colour high compression" (MRC) | L-Sub `TextCompressionRatio*`, `TextHighCompression`, L-XML `Qtbl` | yes (four file sizes, and high compression with MRC) |
| e-Document mode | Fixed settings for legally archived documents (Japan) | L-Sub `TextScanModeEDoc`, L-XML `e-DocMode` | n/a |

## 3. Document types and recognition

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Document type detection | Automatic: Documents / Business cards / Receipts(/Invoices) / Photos, or fixed type, or "Do not detect" | L-Sub `ListView*`, `ComboUnclassified`, L-XML `DocType` | yes (the automatic profile: letters, receipts, business cards, photos) |
| Settings per document type | Own colour, quality, format, destination per detected type | L-Sub `TextSettingForEachDocumentType`, `CheckSaveSettingDocumentType` | yes (each kind is saved as its own profile says; scanned at 300 dpi) |
| Business card data | Name, company, department, job title, address, ZIP, phone, mobile, fax, e-mail, URL, country | L-Main `MetaCard*`, L-Dir `pfuCardRecog.dll`, `Tungsten\OmniPage.ScanSnap.BusinessCards.dll` | partly (contact as a vCard, not all of these fields) |
| Receipt data | Date, vendor, amount, tax, currency, payment method, card type/number, category/sub-category, tax category; invoices: invoice no., due date, terms (English only) | L-Main `MetaReceipt*`, `MetaInvoice*`, L-Sub `TextInvoiceOnlyInUS`, L-Dir `InvoiceOCR.dll` | partly (date, time, shop, total, currency, VAT, payment, tip, fuel; no categories or card numbers) |
| Document date and title | Extracts the document date and a title from the page | L-Sub `TextTitleFormatAutoGenerateDescForDocument`, L-Dir `P2ITITLE.dll`, `TitleDic` | yes (date, sender, kind, subject) |
| Photo date / location | Photo metadata fields | L-Main `MetaPhotoDate`, `MetaPhotoLocation` | no |
| Recognition languages | Document OCR in ~27 languages incl. German, automatic; business cards 11; receipts by country with default currency | L-Sub `TextOCRLanguage*`, `EnvironmentSettingLanguage*` | partly (the languages of Windows, Tesseract or macOS, or PaddleOCR for Latin script; a page in another language is read again in it) |
| Learning from corrections | Corrected business card/receipt fields improve later results ("correct information for other records") | L-Sub `InformationCheckAutoOpenScanWindow`, L-Cfg `AutoCorrect MetaFeedback`, L-Dir `Pfu.ScanSnap.PersonalizeFramework.dll`, `Managed\LightLearning` | no |
| Re-run recognition | "Convert to searchable content data record", choose language/region again | L-Main `MenuReOcr`, `ReOCR*` | yes (read again in another language before saving; finished PDFs can be made searchable) |
| Area OCR | Recognise text in a selected area of a card/receipt image to fill a field | L-Main `ToolTipAreaOCRChange*` | no |
| ScanSnap AI (paid) | Cloud OCR incl. handwriting, AI titles/file names, Auto Linked PDF | L-Sub `ScanSnapAI*`, `TextExplanationAIOcrSearchable` | n/a (PFU service) |

## 4. File names and titles

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Automatic name | `(Date)_(Title)` from the page; scanned date when no date is found | L-Sub `TextTitleTemplate`, `TextTitleFormatAutoGenerate*` | yes |
| Name from card/receipt fields | Pick and order fields (e.g. company + name, receipt date + vendor) with a delimiter `% _ - & { }` | L-Sub `TextTitleOption*`, L-XML `TypFNUseItem` | yes (date, shop, amount and others as placeholders) |
| Custom name | Free text + date (many formats, with/without time and ms) + serial number with n digits | L-Sub `TextYYYYMMDD*`, `TextSerialNumberList*`, L-XML `TypFN*` | yes (`{date}`, `{time}`, `{nr}` and the fields of the document; one date format) |
| Rename after scanning | Ask for a new file name after scanning | L-Sub `CheckSaveFileName`, L-XML `Rename` | yes (name field in main and small window) |
| Never overwrite | Counter on equal names | (implicit) | yes |

## 5. Output formats

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| PDF single / multiple | One PDF for all sheets, or a PDF per n sheets / per page / per sheet (max. 1000 pages) | L-Sub `TextFileFormatPdf*`, `TextExplationMaxPageNum` | yes (one PDF, every sheet, every few pages, or at separator sheets) |
| JPEG | One JPEG per page | L-Sub `TextFileFormatJpeg` | yes |
| Searchable PDF | OCR text layer | L-Sub `TextFileFormatSearchable` | yes (Windows OCR, Tesseract, Apple Vision or PaddleOCR) |
| PDF/A-1b | Archive PDF (no password then) | L-Sub `TextOutputModePDFA_1B`, `TooltipCantSpecifyPassword` | yes (PDF/A-2u, for every PDF without a password) |
| PDF password | Fixed or per-scan password | L-Sub `TextPasswordAddPassword`, `TextPasswordUseFixed`, L-Dir `S2OPassword.exe` | partly (fixed password per profile, AES-256, kept in the system's credential store; none per scan) |
| Word / Excel / PowerPoint | Convert to .docx/.xlsx/.pptx (OmniPage), options: keep layout, colours, pictures, tables, page split | L-Sub `TextFileFormatWord` etc., `OfficeDocument*`, L-Dir `Tungsten\` | no |
| Business card export | CSV, Unicode CSV, tab text, vCard, Unicode vCard, ContactXML; add to Outlook contacts | L-Main `MenuOutputCard*`, `MenuAddToOutlookAsContact` | partly (vCard) |
| Receipt export | CSV of receipt/invoice data | L-Main `MenuOutputReceiptCSV` | yes (a CSV list) |

## 6. Destinations and linked applications

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Save to PC folder | "PC (Scan to file)" or "PC (Manage in ScanSnap Home)" | L-Sub `SaveToFile`, `SaveToHome` | yes (several places at once) |
| Folder per document type | Different folders for documents/cards/receipts/photos | L-Sub `CheckSaveSettingDocumentType` | yes (each profile has its folder) |
| Network folder via PC | Save to a share through the PC | L-Main `TreeViewFolderNetwork` | yes (any path, NAS share works) |
| **Scan to network folder (no PC)** | Scanner writes straight to an SMB share (SMB up to 3.1.1, SMB 1.0 only if switched on and discouraged, NTLMv2, UTF-8 share; needs NTP on the scanner and iX1600 firmware ≥ 0P00 per local file, FAQ says 0H00). Limits: documents only, no OCR, no file name rules, no blank-page or carrier sheet options, multifeed always on | L-Sub `SaveToNAS`, `MsgScanToNW*`, L-XML `NetWorkDirectoriesCommon`, L-FW `ScanToNW_V2100`; W-NWReq, W-NWFaq, W-NAS | yes (iX1600, PDF) |
| NTP setting for the scanner | DHCP/gateway, public server or manual host | L-Common `NTP*`, L-Sub `EnvironmentSettingNTPSetting*` | no |
| Show after scan | Open in ScanSnap Home or File Explorer | L-Sub `TextApplicationShow*` | yes (open the file or show it in its folder) |
| Quick Menu | Choose an app after each scan (favourites, categories) | L-QM | partly (buttons after saving: open, show in folder, open with, e-mail, print) |
| Send e-mail | Attach to a new mail (MAPI), size limit | L-Sub `TextApplicationMail`, L-Dir `ScanToMail.exe` | yes (as an attachment, with fixed recipients per profile; no size limit) |
| Print | Print after scanning | L-Sub `TextApplicationPrint`, L-Dir `ScanToPrint.exe` | yes (asks first) |
| User-added apps | Up to 10 own programs that get PDF/JPEG (or vCard for cards) | L-Sub `AddAndDeleteAppDialog*`, `SettingAddApplication*` | partly (open with a program or script of your choice) |
| Drag to app | Drag results to OneNote, Teams, SharePoint Online, Notion, "Drag to save" | L-Common `*SettingWindowsTitle`, L-Dir `DragTo*.ini` | no |
| Cloud via PC client | Dropbox, Google Drive, OneDrive, iCloud, Evernote desktop apps | L-Sub `AppDropbox` etc. | partly (synced folders, WebDAV such as Nextcloud, and S3; no Dropbox, Google Drive or OneDrive account) |
| ScanSnap Cloud | Scanner uploads via PFU's server to Box, Dropbox, Evernote, Google Drive/Photos, OneDrive, accounting services (Expensify, Xero, QuickBooks, freee, …) | L-Sub `TemplateTitleCloud`, `Concur`, `Xero`, …; W-Feat | n/a (PFU service) |
| ScanSnap Mail | Scanner e-mails the scan via PFU's server (monthly limit) | L-Main `CloudMsgMailSendingLimitError`; W-Scan | n/a |
| Mobile device | Send to ScanSnap Home Mobile on a phone | L-Sub `TextPresetToMobile` | partly (phones scan through AirScan, and use the web interface of the service) |
| Business apps | QuickBooks, Salesforce CRM, SharePoint, Excel link, Tungsten/ABBYY scan-to-PDF | L-Sub `TextApplication*` | n/a |
| SDK applications | Third-party apps use a profile exclusively (Web SDK) | L-Sub `TextApplicationSDK`, `TextDisableScanButton`, L-Dir `WebSdk` | partly (local API, command line, MQTT) |

## 7. Library (document management)

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Library database | Every scan is a "content data record" in a SQLite library with thumbnails | L-XML/`Managed\ScanSnapHome.db` | no (only a list of the last 50 saved documents) |
| Views | Thumbnails, summary list, detailed list per document type | L-Main `MenuThumbnailList`, `MenuSummaryList`, `MenuDetailList` | no |
| Navigation | By document type, scan history (today … 1 year+), recent scans, recently viewed, tags, favourites, company/vendor index | L-Main `TreeView*` | no |
| Search | Keywords, full-text search (search index database), title, tag, date range by date type, company, name, vendor, search history | L-Main `SearchCondition*`, `Managed\ScanSnapHomeSearch.db` | no |
| Tags and favourites | Add/rename/delete tags, bulk tags, favourites | L-Main `ContextMenuAddTag`, `Bookmark*` | no |
| Content information | Edit title, document date, memo, card/receipt fields; multiple records at once | L-Main `ContextMenuEditContentMeta`, `MetaInfo*` | partly (date, sender, kind, subject and amount, before saving) |
| Change document type | Re-classify a record | L-Main `ContextMenuChangeDocType` | partly (a saved document can move to the folder of another profile) |
| Sort | By title, scan date, document date, modified date, sync date | L-Main `*ButtonTooltip` | no |
| Folders | Create/rename/delete folders, assign up to 400 existing PC/network folders to the library, refresh | L-Main `MenuAllocateDirectory`, `FolderNumberError` | no |
| Import files | Drag existing PDF/JPEG files into the library | L-Main `ButtonAddNewFile`, `TreeViewImport` | partly (pages from PDF and picture files join a scan) |
| Recycle bin | Move to bin, restore, empty | L-Main `MenuDustbox`, `MenuRevertDustbox` | no |
| Quick actions | Open address in Google Maps, start mail to the card's e-mail, open URL | L-Main `GpsButtonTooltip`, `MailButtonTooltip`, `EarthButtonTooltip` | no |
| Library export/import | Export/import records with tags (`.sswa`), suspend/resume | L-UD | no |
| Data Sync | Share the library between PCs/phones via Dropbox/Google Drive/OneDrive | L-Sub `DataSync*` | no |
| Data conversion | Import from ScanSnap Organizer, CardMinder, ScanSnap Receipt, Business card filing OCR, ScanSnap Manager profiles | L-Conv, L-Main `MenuTransport*` | n/a |

## 8. Viewer (page editing)

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Rotate pages | 90° left/right, 180° | L-View `ID_MENUITEM_*90` | yes |
| Delete pages | Delete selected pages | L-View `ID_MENUITEM_DELETE` | yes |
| Reorder pages | Drag to sort | L-View `FAIL_DRAGDROP`, `IDS_PROGRESS_MOVE` | yes |
| Undo | Undo last action | L-View `ID_EDIT_UNDO` | yes (several steps) |
| Insert pages | Insert pages from another PDF/JPEG before/after | L-View `ID_INSERT_PAGE`, `IDC_INSERT*` | yes |
| Copy/cut/paste pages | Between documents | L-View `ID_COPY_PAGE` | partly (a page can move to another document of the stack) |
| Merge two pages | Horizontally or vertically into one page | L-View `ID_MERGE_PAGE*` | yes |
| Crop | Crop a page manually | L-View `ID_PAGE_CUT` | yes |
| Manual deskew | Deskew by angle or by dragging | L-View `ID_MANUAL_ANGLE`, `IDC_STATICANGLE` | yes |
| Remove newspaper background | Remove background colour | L-View `ID_DELETE_PAGE_COLOR` | yes ("White background") |
| Book image correction | Flatten curved book pages (SV600) | L-View `IDS_BOOK` | n/a |
| Zoom/views | Fit page/width/height, marquee zoom, page number, pages panel | L-View `ID_ZOOM_*` | yes |
| Print, Save as | Print a document, save a copy | L-View `ID_FILE_PRINT`, `ID_SAVE_AS` | partly (print after saving) |
| Password-protected PDFs | Open with password, handles PDF/A and signatures | L-View `PW_DLG_PROMPT`, `IDS_SAVE_PDFA` | n/a |

## 9. Profiles

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Profiles | Named sets of all settings, shown in the scan window and on the panel; up to 30 per scanner | L-Sub `ContextMenu*Profile`; W-Users | yes |
| Templates | Start a new profile from templates (personal, business, cloud, receipts, …) | L-Sub `TemplateTitle*` | partly (ready-made profiles that can be copied) |
| Icons and colours | Icon and colour per profile, shown on the panel | L-Sub `SelectProfileIconWindowTitle`, L-XML `ProfileIcon` | partly (an icon for the panel, no colour) |
| Copy/delete/reorder | Manage profiles; panel order per scanner | L-Sub `ContextMenuCopyProfile`, L-XML `Devices/Device/Profiles` | yes |
| Import/export | Export profiles to a file (`.sswp`) and import; convert profiles from another scanner | L-Sub `TextImportExport*`, `PopupMenuImportFrom*` | partly (a backup holds all settings; on Windows ScanSnap Home's profiles can be taken over) |
| Sync between scanners | Synchronise profiles between several scanners | L-Sub `EnvironmentSettingSynchronizeCheckBox` | n/a |

## 10. Touch panel, users, several PCs

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Several PCs per scanner | Each PC is a user on the panel; select the user to get its profiles | L-Sub `TextReadingAnotherPC`; W-Feat | yes (Lectoscan is its own user) |
| User name and colour | Name and colour on the panel and the [Scan] button; warning on duplicates | L-Sub `EnvironmentSettingUser*`, `NotifyDuplicateUserName`, L-Cfg `UserSetting` | partly (fixed name "Lectoscan") |
| Device name | Computer name shown on the panel | L-Sub `TextEnvironmentDeviceSettingDescriptionNew` | no |
| Display of profiles | Normal mode (all users' profiles) or privacy mode/"Connected user" (only while connected) | L-Sub `SettingAllUserProfileDisplayMode*`, `SettingPrivacyProfileDisplayMode*`; W-Users | no (read only: Lectoscan reads the user list) |
| Auto-open scan window | Show the scan window when the scanner is turned on; toast "ready to scan with profile …" | L-Sub `TextCheckAutoOpenScanWindow`, L-Main `ToastMessageScannerPowerOn` | partly (tray app waits for the button) |
| Panel settings (on the device) | Wi-Fi, power, sounds, brightness, language, maintenance menu | W-Notice, W-Power | n/a (done on the panel) |

## 11. Scanner management

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Find and add scanners | Search on the network, add/remove, several scanners | L-Sub `EnvironmentSettingScannerInfoScannerAdd` | partly (search, remembered address, choice between several; one scanner at a time) |
| Connect via IP address | Manual IP | L-Sub `SpecifyIPAddressView*` | yes |
| Wi-Fi setup | Set up the scanner's Wi-Fi via USB, Bluetooth or the panel; access point or direct; WPA/WPA2 Personal/Enterprise | L-Sub `TextWiFi*`, `TextWifiBT*`, L-Dir `SsWifiTool` | no |
| Certificates | Register CA or client certificate (PKCS #12) for enterprise Wi-Fi | L-Sub `RegisterCertificate*` | no |
| Wi-Fi status | SSID, signal, IP method, IP of the scanner | L-Sub `TextWiFiNetworkStatus*` | no |
| Connection repair | "Recover" the connection, Wi-Fi troubleshooter | L-Sub `EnvironmentSettingScannerInfoRepair*`, L-Dir `SsWifiTroubleShoot` | partly (clear error messages, "ScanSnap Home beenden") |
| Startup notice port | Port for the scanner's power-on notice (53220–65535) | L-Sub `EnvironmentSettingScannerNetwork*` | no |
| Scanner details | Model, name, serial, firmware, connection type, power supply, total page count | L-Sub `ScannerDetailInfo*` | partly (model, firmware, sheets scanned) |
| Power settings | Startup mode Normal/Fast; automatic power off 20 min/1/2/4/8 h/never (iX1600 warns 5 min before) | L-Sub `SettingAutoPowerOff*`; W-Power | no |
| Consumable status | Sheets scanned, roller set count (iX1600 replacement every 200,000 sheets), reset after replacement; panel shows a notice | L-Sub `MenuManagementConsumables`, `TextRollerSetFrequency`, `MessageResetRollerSetFrequency`; W-Roller | partly (wear of the roller set, with a hint when it is due; no reset) |
| Cleaning | Glass daily; inside when dusty; dirt and streak notices (no cleaning counter on the iX1600) | W-Clean, W-Notice | partly (the glass hint above) |
| Firmware update | Check and update (iX1600: from the PC or on the panel; some features need newer firmware) | L-Sub `ButtonOpenFirmUpdate`, `MessageErrorFirmup*`, L-Dir `SsWizard\PfuSsFirmwareUpdate.exe`; W-Notice | no (only the version is shown) |
| Calibration tools | Magnification and offset adjustment | L-Dir `SsMagAdjust`, `SsOffsetAdjust` | no |

## 12. Notifications and behaviour

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Saved notice | Toast "Business cards are saved to …", "sent to …" | L-Sub `EnvironmentSettingGeneralConservationCompleteCheck`, L-Main `ToastNotification*` | yes |
| Progress window | Progress while scanning/recognising/saving | L-Sub `EnvironmentSettingGeneralShowScanProgress`, L-Main `StatusBar*` | yes |
| Error notices | Jam, multifeed, dirty sensor, optical error, battery, disconnected | L-Main `CloudMsg*`, L-Sub `DeviceStatus*` | yes (jam, double feed, cover open, stopped, empty feeder, busy, fault in the scanner) |
| Tray icon | Select scanner/profile, open scan window, local/cloud mode, exit | L-Tray | yes (tray, single instance) |
| Autostart | Start with Windows | L-Cfg `AutoStartScannerUI` | yes |
| Online update | ScanSnap Online Update for the software | L-Main `MenuOnlineUpdate` | yes (not in the Flatpak) |
| Logs and support | Collect logs, system info, cleaner, checker | L-Main `MenuLogCollect`, L-Dir `SupportTools` | yes ("Save diagnostics", without private data) |
| Usage data | Improvement programme (anonymous usage) | L-Sub `EnvironmentSetingAccountScanSnapCloudScanSnapImprovement*` | n/a (Lectoscan sends nothing) |
| Proxy | Proxy server with authentication | L-Sub `ProxyServerSetting*` | n/a |
| PDF temp backup | Keep PDF copies when overwriting (size limit) | L-Sub `EnvironmentSettingBackup*` | n/a (Lectoscan never overwrites a file) |

## 13. Accounts, licence, cloud

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| ScanSnap account | Sign-in (e-mail, Apple, Google, Microsoft, 2FA) | L-Sub `TextSocialLogin*`, `TextMfa*` | n/a |
| Licence activation | Activation within 14 days, tied to a scanner | L-Sub `EnvironmentSettingAccount*` | n/a (not needed) |
| ScanSnap Cloud+ | Subscription, AI page quota | L-Sub `EnvSettingAccount*` | n/a |

## Counts

| Area | Features listed |
| --- | --- |
| 1. Scanning and feeding | 21 |
| 2. Image processing | 12 |
| 3. Document types and recognition | 11 |
| 4. File names and titles | 5 |
| 5. Output formats | 8 |
| 6. Destinations and linked apps | 17 |
| 7. Library | 15 |
| 8. Viewer | 14 |
| 9. Profiles | 6 |
| 10. Panel, users, PCs | 6 |
| 11. Scanner management | 13 |
| 12. Notifications and behaviour | 10 |
| 13. Accounts and cloud | 3 |
| **Total** | **141** |

## Protocol questions these features raise

Lectoscan only knows the scan path and the user/profile list. These need captures of ScanSnap Home
(only the user can make them, see `tools/capture/`):

- **Scanner details, consumables, power settings, firmware version:** ScanSnap Home reads and writes
  them over Wi-Fi (Preferences > Scanner). Probably control calls (`0x41` sub-codes not yet seen) or
  SCSI commands on the scan channel. Capture: open Preferences > Scanner > Details, Check consumable
  status, Power settings (change and change back).
- **Multifeed detection:** D4 byte 4 per the iX500 write-up (`0xD0` ultrasonic, `0` off; see
  `docs/protocol/ix1600-notes.md`, "Double feed"); capture one scan each with "None", "Check
  length" and "Check overlapping" to confirm it on the iX1600 and find the length check.
- **Paper size, long page, manual feed, paper protection, glossy notice, vertical streaks:** compare
  D4/E9 blocks of scans with each option changed.
- **B&W and gray from the scanner:** clearing D4 byte 14 was not enough; capture a gray and a B&W
  scan.
- **Panel notifications** (dirt, consumables, firmware) are shown by the scanner itself; whether
  they are readable over the network is unknown.
