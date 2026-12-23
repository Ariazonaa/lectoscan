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

"Lectoscan today" refers to Lectoscan as of 2026-12-13: **yes** = present, **partly** =
present in a smaller form, **no** = missing, **n/a** = does not apply (other model, PFU service).

## 1. Scanning and feeding (settings sent to the scanner or chosen per scan)

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Image quality | Automatic, Normal 150, Better 200, Best 300, Excellent 600 dpi (B&W doubles: 300/400/600/1200) | L-Main `DisplayName_ImageQuality_*` | yes, without Automatic: [Ricoh's page](https://www.pfu.ricoh.com/global/scanners/scansnap/ix1600/) says it means 300 dpi for paper with a short side under 105 mm and 200 dpi for the rest, so Lectoscan's usual 300 dpi is never less. More than 300 dpi for small paper would mean scanning every sheet at 600 dpi (10 instead of 40 sheets per minute), as the resolution is sent before the sheet is fed |
| Colour mode | Automatic, Color, Gray, B & W; "Auto: depends on the document type" | L-Sub `TextColorType*`, `TextMixedMode` | yes (always scanned in colour; grey, B&W and the automatic choice per page made on the PC; B&W only in PDFs, JPEG files get grey) |
| Scanning side | Duplex / Simplex | L-Sub `TextScanningSide*` | yes |
| Document size | Automatic detection, A4, A5, A6, B5, B6, Letter, Legal, postcard, business card, custom sizes (50.8–216 × 50.8–360 mm, "Automatic length") | L-Sub `TextPaperSize*`, `TextAddCustomPaper*` | partly (always full width; edges found on the PC by cropping) |
| Feed mode | Normal scan (whole stack), Continuous scan (several batches into one file, "Finish/Continue scanning"), Manual scan (one by one), Manual scan with front/back merging | L-Sub `TextMode*`, `ButtonScanConfirm*`, L-XML `Continue` | partly ("Weiter scannen" adds a batch; no manual-feed mode) |
| Auto-scan next sheet | During continuous scan, start automatically when the next sheet is inserted | L-Sub `CheckAutoScanIx1300`, L-XML `AutoScan` | no |
| Waiting time before scan | Delay after pressing [Scan] | L-Sub `CheckScanWaitTime` | yes (per profile, up to 30 s, for scans started in the app or by shortcut) |
| Merge both sides | Merges the front and back of a document folded in half into one image (A3 in two passes) | L-Sub `CheckFrontBackMerging`, `TextForceConcatenated*` (merge at top/bottom/left/right edge if automatic merging fails) | no |
| Carrier sheet | Scan A3/B4/11×17 folded in the carrier sheet and save as one spread, or fragile documents as two images; size auto/A3/B4/11×17 | L-Sub `CarrierSheet*`, L-Dir `Option\SSCarrierSheetOption`, `A4ToA3.dll` | no |
| Long page scanning | Documents longer than the scan area (iX1600: up to 3000 mm, 863 mm in some modes, Normal/Better quality only, hold [Scan]) | L-Sub `TextScanningLongPaper`, L-Main `CloudMsgLongPaperError`; W-Spec | no |
| Multifeed detection | None / Check length / Check overlapping (ultrasonic); scanner reports "Document overlapping was detected" | L-Sub `TextMultifeedDetection*`, L-Main `CloudMsgMultiFeed`; W-Spec | partly: ultrasonic on/off per profile (D4 byte 4) and the message; length check not yet; not seen on the iX1600 yet |
| Paper protection | Do not start / stop if a document is fed skewed (ADF only) | L-Sub `CheckPaperProtectionIx1300`, `TextPaperProtection*`, L-XML `PaperProtection` | no |
| Glossy paper notice | Notify when glossy paper is detected | L-Sub `CheckGlossyPaperDetection`, L-XML `CheckGlossyPaper` | no |
| Reduce vertical streaks | Hides streaks caused by dirt on the glass; toast suggests cleaning | L-Sub `CheckReduceStraightLine`, L-Main `ToastNotificationExistVerticalStreaks` | no |
| Dust (glass) detection | Panel notification "glass is dirty", can be switched off | W-Notice | no |
| Check image after scanning | Show the image before it is saved | L-Sub `CheckAfterScanningConfirmImageSave`, L-XML `CheckImage` | yes (main window preview) |
| Scan from PC or panel | Start from the scan window or with [Scan] on the touch panel | L-Sub `TooltipStartScan`, W-Scan | yes |
| Temporary scan settings | Change colour/sides/quality/feed for one scan in the scan window, per document type | L-Sub `ScanWindow_TemporarySettings_*`, L-XML `TemporaryScanInfo` | yes (quick choices Dokument/Foto/Einseitig/Grau) |
| Cancel a scan | Cancel during scanning | L-Sub `DuringCancelMessage` | yes |
| Save RAW data | Keep the unedited original image so it can be re-processed | L-Sub `TextSaveRawData`, `TextExplainRawData`, L-Cfg `SaveRawData` | partly (scanner JPEG kept until saving; not stored) |
| Fluorescent flicker, page turning / timed mode, book spreads | SV600 (overhead) only | L-Sub `CheckFluorescentLamp`, `TextScanBeginSettings*`, `TextScanPaperSpread*` | n/a |

## 2. Image processing (on the PC)

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Deskew (paper) | Corrects a skewed document | L-Sub `CorrectPaperSkew`, L-XML `PaperDeskew` | yes |
| Deskew by text | Straighten by the text lines | L-Sub `TextScanModeOptionAutomaticallyCorrect`, L-XML `Config/Deskew` | yes (with "Straighten", documents only, up to ±5°) |
| Crop to paper | Cut to the paper edge (with automatic size) | L-XML `Crop`, `CropComplex`, L-Dir `P2iCrppr.dll` | yes |
| Rotation | Automatic, automatic by face detection (photos), none, 90/180/270 (horizontal/vertical binding for duplex) | L-Sub `TextDirectionTypee*`, L-Dir `OrientationDetectorWithFace` | partly (automatic by text, manual turn; no fixed rotation, no faces) |
| Blank page removal | Leaves out blank pages | L-Sub `TextAutoDeleteBlankPage`, L-XML `BlnkSkip` | yes |
| Reduce bleed-through | Removes text showing through from the back | L-Sub `TextScanModeOptionReduceShowThrough` | no |
| Increase text contrast | Sharper text | L-Sub `TextScanModeOptionClarifyLetters` | no |
| Thicken colour images | Darker/thicker strokes | L-Sub `TextScanModeOptionDarkenessColor`, L-XML `Thinknes` | no |
| Brightness (B & W) | Threshold for black and white | L-Sub `TextScanModeOptionAdjustDensity` | no |
| Photo corrections | Auto enhancement, fading correction, red-eye correction | L-Sub `TextAutoEnhancement`, `TextFadingCorrection`, `TextRedEyeCorrection`, L-XML `AutoEnhancement` etc. | no |
| Compression rate | Five steps from low to high; "colour high compression" (MRC) | L-Sub `TextCompressionRatio*`, `TextHighCompression`, L-XML `Qtbl` | partly (scanner JPEG kept; grey/crop re-encoded at fixed quality) |
| e-Document mode | Fixed settings for legally archived documents (Japan) | L-Sub `TextScanModeEDoc`, L-XML `e-DocMode` | n/a |

## 3. Document types and recognition

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Document type detection | Automatic: Documents / Business cards / Receipts(/Invoices) / Photos, or fixed type, or "Do not detect" | L-Sub `ListView*`, `ComboUnclassified`, L-XML `DocType` | no |
| Settings per document type | Own colour, quality, format, destination per detected type | L-Sub `TextSettingForEachDocumentType`, `CheckSaveSettingDocumentType` | no |
| Business card data | Name, company, department, job title, address, ZIP, phone, mobile, fax, e-mail, URL, country | L-Main `MetaCard*`, L-Dir `pfuCardRecog.dll`, `Tungsten\OmniPage.ScanSnap.BusinessCards.dll` | no |
| Receipt data | Date, vendor, amount, tax, currency, payment method, card type/number, category/sub-category, tax category; invoices: invoice no., due date, terms (English only) | L-Main `MetaReceipt*`, `MetaInvoice*`, L-Sub `TextInvoiceOnlyInUS`, L-Dir `InvoiceOCR.dll` | no |
| Document date and title | Extracts the document date and a title from the page | L-Sub `TextTitleFormatAutoGenerateDescForDocument`, L-Dir `P2ITITLE.dll`, `TitleDic` | no |
| Photo date / location | Photo metadata fields | L-Main `MetaPhotoDate`, `MetaPhotoLocation` | no |
| Recognition languages | Document OCR in ~27 languages incl. German, automatic; business cards 11; receipts by country with default currency | L-Sub `TextOCRLanguage*`, `EnvironmentSettingLanguage*` | partly (Windows OCR uses the profile languages; Tesseract deu+eng) |
| Learning from corrections | Corrected business card/receipt fields improve later results ("correct information for other records") | L-Sub `InformationCheckAutoOpenScanWindow`, L-Cfg `AutoCorrect MetaFeedback`, L-Dir `Pfu.ScanSnap.PersonalizeFramework.dll`, `Managed\LightLearning` | no |
| Re-run recognition | "Convert to searchable content data record", choose language/region again | L-Main `MenuReOcr`, `ReOCR*` | no |
| Area OCR | Recognise text in a selected area of a card/receipt image to fill a field | L-Main `ToolTipAreaOCRChange*` | no |
| ScanSnap AI (paid) | Cloud OCR incl. handwriting, AI titles/file names, Auto Linked PDF | L-Sub `ScanSnapAI*`, `TextExplanationAIOcrSearchable` | n/a (PFU service) |

## 4. File names and titles

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Automatic name | `(Date)_(Title)` from the page; scanned date when no date is found | L-Sub `TextTitleTemplate`, `TextTitleFormatAutoGenerate*` | no |
| Name from card/receipt fields | Pick and order fields (e.g. company + name, receipt date + vendor) with a delimiter `% _ - & { }` | L-Sub `TextTitleOption*`, L-XML `TypFNUseItem` | no |
| Custom name | Free text + date (many formats, with/without time and ms) + serial number with n digits | L-Sub `TextYYYYMMDD*`, `TextSerialNumberList*`, L-XML `TypFN*` | yes (`{datum}`, `{zeit}`, `{nr}`; one date format) |
| Rename after scanning | Ask for a new file name after scanning | L-Sub `CheckSaveFileName`, L-XML `Rename` | yes (name field in main and small window) |
| Never overwrite | Counter on equal names | (implicit) | yes |

## 5. Output formats

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| PDF single / multiple | One PDF for all sheets, or a PDF per n sheets / per page / per sheet (max. 1000 pages) | L-Sub `TextFileFormatPdf*`, `TextExplationMaxPageNum` | partly (one PDF; no split) |
| JPEG | One JPEG per page | L-Sub `TextFileFormatJpeg` | partly (CLI saves JPEGs, app saves PDF) |
| Searchable PDF | OCR text layer | L-Sub `TextFileFormatSearchable` | yes (Windows OCR / Tesseract) |
| PDF/A-1b | Archive PDF (no password then) | L-Sub `TextOutputModePDFA_1B`, `TooltipCantSpecifyPassword` | yes (PDF/A-2b, the default for every PDF without password) |
| PDF password | Fixed or per-scan password | L-Sub `TextPasswordAddPassword`, `TextPasswordUseFixed`, L-Dir `S2OPassword.exe` | partly (fixed password per profile, AES-256, kept in the system's credential store; none per scan) |
| Word / Excel / PowerPoint | Convert to .docx/.xlsx/.pptx (OmniPage), options: keep layout, colours, pictures, tables, page split | L-Sub `TextFileFormatWord` etc., `OfficeDocument*`, L-Dir `Tungsten\` | no |
| Business card export | CSV, Unicode CSV, tab text, vCard, Unicode vCard, ContactXML; add to Outlook contacts | L-Main `MenuOutputCard*`, `MenuAddToOutlookAsContact` | no |
| Receipt export | CSV of receipt/invoice data | L-Main `MenuOutputReceiptCSV` | no |

## 6. Destinations and linked applications

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Save to PC folder | "PC (Scan to file)" or "PC (Manage in ScanSnap Home)" | L-Sub `SaveToFile`, `SaveToHome` | yes (folder, recent five folders) |
| Folder per document type | Different folders for documents/cards/receipts/photos | L-Sub `CheckSaveSettingDocumentType` | no |
| Network folder via PC | Save to a share through the PC | L-Main `TreeViewFolderNetwork` | yes (any path, NAS share works) |
| **Scan to network folder (no PC)** | Scanner writes straight to an SMB share (SMB up to 3.1.1, SMB 1.0 only if switched on and discouraged, NTLMv2, UTF-8 share; needs NTP on the scanner and iX1600 firmware ≥ 0P00 per local file, FAQ says 0H00). Limits: documents only, no OCR, no file name rules, no blank-page or carrier sheet options, multifeed always on | L-Sub `SaveToNAS`, `MsgScanToNW*`, L-XML `NetWorkDirectoriesCommon`, L-FW `ScanToNW_V2100`; W-NWReq, W-NWFaq, W-NAS | no |
| NTP setting for the scanner | DHCP/gateway, public server or manual host | L-Common `NTP*`, L-Sub `EnvironmentSettingNTPSetting*` | no |
| Show after scan | Open in ScanSnap Home or File Explorer | L-Sub `TextApplicationShow*` | partly ("Öffnen" opens the file/folder) |
| Quick Menu | Choose an app after each scan (favourites, categories) | L-QM | no |
| Send e-mail | Attach to a new mail (MAPI), size limit | L-Sub `TextApplicationMail`, L-Dir `ScanToMail.exe` | no |
| Print | Print after scanning | L-Sub `TextApplicationPrint`, L-Dir `ScanToPrint.exe` | no |
| User-added apps | Up to 10 own programs that get PDF/JPEG (or vCard for cards) | L-Sub `AddAndDeleteAppDialog*`, `SettingAddApplication*` | no |
| Drag to app | Drag results to OneNote, Teams, SharePoint Online, Notion, "Drag to save" | L-Common `*SettingWindowsTitle`, L-Dir `DragTo*.ini` | no |
| Cloud via PC client | Dropbox, Google Drive, OneDrive, iCloud, Evernote desktop apps | L-Sub `AppDropbox` etc. | partly (saving into the synced folder works) |
| ScanSnap Cloud | Scanner uploads via PFU's server to Box, Dropbox, Evernote, Google Drive/Photos, OneDrive, accounting services (Expensify, Xero, QuickBooks, freee, …) | L-Sub `TemplateTitleCloud`, `Concur`, `Xero`, …; W-Feat | n/a (PFU service) |
| ScanSnap Mail | Scanner e-mails the scan via PFU's server (monthly limit) | L-Main `CloudMsgMailSendingLimitError`; W-Scan | n/a |
| Mobile device | Send to ScanSnap Home Mobile on a phone | L-Sub `TextPresetToMobile` | no |
| Business apps | QuickBooks, Salesforce CRM, SharePoint, Excel link, Tungsten/ABBYY scan-to-PDF | L-Sub `TextApplication*` | n/a |
| SDK applications | Third-party apps use a profile exclusively (Web SDK) | L-Sub `TextApplicationSDK`, `TextDisableScanButton`, L-Dir `WebSdk` | no |

## 7. Library (document management)

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Library database | Every scan is a "content data record" in a SQLite library with thumbnails | L-XML/`Managed\ScanSnapHome.db` | no |
| Views | Thumbnails, summary list, detailed list per document type | L-Main `MenuThumbnailList`, `MenuSummaryList`, `MenuDetailList` | no |
| Navigation | By document type, scan history (today … 1 year+), recent scans, recently viewed, tags, favourites, company/vendor index | L-Main `TreeView*` | no |
| Search | Keywords, full-text search (search index database), title, tag, date range by date type, company, name, vendor, search history | L-Main `SearchCondition*`, `Managed\ScanSnapHomeSearch.db` | no |
| Tags and favourites | Add/rename/delete tags, bulk tags, favourites | L-Main `ContextMenuAddTag`, `Bookmark*` | no |
| Content information | Edit title, document date, memo, card/receipt fields; multiple records at once | L-Main `ContextMenuEditContentMeta`, `MetaInfo*` | no |
| Change document type | Re-classify a record | L-Main `ContextMenuChangeDocType` | no |
| Sort | By title, scan date, document date, modified date, sync date | L-Main `*ButtonTooltip` | no |
| Folders | Create/rename/delete folders, assign up to 400 existing PC/network folders to the library, refresh | L-Main `MenuAllocateDirectory`, `FolderNumberError` | no |
| Import files | Drag existing PDF/JPEG files into the library | L-Main `ButtonAddNewFile`, `TreeViewImport` | no |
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
| Insert pages | Insert pages from another PDF/JPEG before/after | L-View `ID_INSERT_PAGE`, `IDC_INSERT*` | no |
| Copy/cut/paste pages | Between documents | L-View `ID_COPY_PAGE` | no |
| Merge two pages | Horizontally or vertically into one page | L-View `ID_MERGE_PAGE*` | no |
| Crop | Crop a page manually | L-View `ID_PAGE_CUT` | no |
| Manual deskew | Deskew by angle or by dragging | L-View `ID_MANUAL_ANGLE`, `IDC_STATICANGLE` | no |
| Remove newspaper background | Remove background colour | L-View `ID_DELETE_PAGE_COLOR` | no |
| Book image correction | Flatten curved book pages (SV600) | L-View `IDS_BOOK` | n/a |
| Zoom/views | Fit page/width/height, marquee zoom, page number, pages panel | L-View `ID_ZOOM_*` | partly (large preview) |
| Print, Save as | Print a document, save a copy | L-View `ID_FILE_PRINT`, `ID_SAVE_AS` | no |
| Password-protected PDFs | Open with password, handles PDF/A and signatures | L-View `PW_DLG_PROMPT`, `IDS_SAVE_PDFA` | n/a |

## 9. Profiles

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Profiles | Named sets of all settings, shown in the scan window and on the panel; up to 30 per scanner | L-Sub `ContextMenu*Profile`; W-Users | partly (one setting set + four quick choices; one panel profile) |
| Templates | Start a new profile from templates (personal, business, cloud, receipts, …) | L-Sub `TemplateTitle*` | no |
| Icons and colours | Icon and colour per profile, shown on the panel | L-Sub `SelectProfileIconWindowTitle`, L-XML `ProfileIcon` | no |
| Copy/delete/reorder | Manage profiles; panel order per scanner | L-Sub `ContextMenuCopyProfile`, L-XML `Devices/Device/Profiles` | no |
| Import/export | Export profiles to a file (`.sswp`) and import; convert profiles from another scanner | L-Sub `TextImportExport*`, `PopupMenuImportFrom*` | partly (Lectoscan backup holds its settings; ScanSnap Home import planned, see `scansnap-home-profiles.md`) |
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
| Find and add scanners | Search on the network, add/remove, several scanners | L-Sub `EnvironmentSettingScannerInfoScannerAdd` | yes (discovery, remembered address) |
| Connect via IP address | Manual IP | L-Sub `SpecifyIPAddressView*` | yes (`--ip`, settings) |
| Wi-Fi setup | Set up the scanner's Wi-Fi via USB, Bluetooth or the panel; access point or direct; WPA/WPA2 Personal/Enterprise | L-Sub `TextWiFi*`, `TextWifiBT*`, L-Dir `SsWifiTool` | no |
| Certificates | Register CA or client certificate (PKCS #12) for enterprise Wi-Fi | L-Sub `RegisterCertificate*` | no |
| Wi-Fi status | SSID, signal, IP method, IP of the scanner | L-Sub `TextWiFiNetworkStatus*` | no |
| Connection repair | "Recover" the connection, Wi-Fi troubleshooter | L-Sub `EnvironmentSettingScannerInfoRepair*`, L-Dir `SsWifiTroubleShoot` | partly (clear error messages, "ScanSnap Home beenden") |
| Startup notice port | Port for the scanner's power-on notice (53220–65535) | L-Sub `EnvironmentSettingScannerNetwork*` | no |
| Scanner details | Model, name, serial, firmware, connection type, power supply, total page count | L-Sub `ScannerDetailInfo*` | no |
| Power settings | Startup mode Normal/Fast; automatic power off 20 min/1/2/4/8 h/never (iX1600 warns 5 min before) | L-Sub `SettingAutoPowerOff*`; W-Power | no |
| Consumable status | Sheets scanned, roller set count (iX1600 replacement every 200,000 sheets), reset after replacement; panel shows a notice | L-Sub `MenuManagementConsumables`, `TextRollerSetFrequency`, `MessageResetRollerSetFrequency`; W-Roller | no |
| Cleaning | Glass daily; inside when dusty; dirt and streak notices (no cleaning counter on the iX1600) | W-Clean, W-Notice | no |
| Firmware update | Check and update (iX1600: from the PC or on the panel; some features need newer firmware) | L-Sub `ButtonOpenFirmUpdate`, `MessageErrorFirmup*`, L-Dir `SsWizard\PfuSsFirmwareUpdate.exe`; W-Notice | no |
| Calibration tools | Magnification and offset adjustment | L-Dir `SsMagAdjust`, `SsOffsetAdjust` | no |

## 12. Notifications and behaviour

| Feature | What it does | Source | Lectoscan today |
| --- | --- | --- | --- |
| Saved notice | Toast "Business cards are saved to …", "sent to …" | L-Sub `EnvironmentSettingGeneralConservationCompleteCheck`, L-Main `ToastNotification*` | partly (small window shows the result) |
| Progress window | Progress while scanning/recognising/saving | L-Sub `EnvironmentSettingGeneralShowScanProgress`, L-Main `StatusBar*` | yes |
| Error notices | Jam, multifeed, dirty sensor, optical error, battery, disconnected | L-Main `CloudMsg*`, L-Sub `DeviceStatus*` | partly (jam, empty feeder, busy, not selected) |
| Tray icon | Select scanner/profile, open scan window, local/cloud mode, exit | L-Tray | yes (tray, single instance) |
| Autostart | Start with Windows | L-Cfg `AutoStartScannerUI` | yes |
| Online update | ScanSnap Online Update for the software | L-Main `MenuOnlineUpdate` | no |
| Logs and support | Collect logs, system info, cleaner, checker | L-Main `MenuLogCollect`, L-Dir `SupportTools` | no |
| Usage data | Improvement programme (anonymous usage) | L-Sub `EnvironmentSetingAccountScanSnapCloudScanSnapImprovement*` | n/a (Lectoscan sends nothing) |
| Proxy | Proxy server with authentication | L-Sub `ProxyServerSetting*` | n/a |
| PDF temp backup | Keep PDF copies when overwriting (size limit) | L-Sub `EnvironmentSettingBackup*` | no |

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
- **Scan to network folder:** profile with `NetWorkDirectoriesCommon` is written to the scanner
  (profile write `0x0810`/`0x0110` with extra keys) plus NTP settings; credentials go to the
  scanner. Capture the creation of a test network-folder profile against a throwaway share.
- **Panel notifications** (dirt, consumables, firmware) are shown by the scanner itself; whether
  they are readable over the network is unknown.
