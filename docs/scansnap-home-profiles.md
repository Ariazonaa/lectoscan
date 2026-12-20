# Taking over ScanSnap Home profiles

Research notes (2026-12-13, ScanSnap Home on Windows 11 with an iX1600). Everything was read only;
nothing of ScanSnap Home was changed. All values below are placeholders or the meanings of codes,
never the user's real folders, names or IDs.

## Where the data lives

| Source | What it holds | Needed |
| --- | --- | --- |
| `%APPDATA%\PFU\ScanSnap Home\Managed\Profiles\PfuSsHome.xml` | All profiles: name, save folder, file name rule, resolution, colour, sides, … | yes |
| `HKCU\Software\PFU\ScanSnap Home\Config`, value `HomeFolder` (REG_SZ) | Root folder for saved files; relative profile folders are below it | yes |
| Scanner's user list (control call `0x0100`, saved by Lectoscan's pairing as `backups/benutzerliste-*.json`) | Per user and profile: name and the scan settings the panel uses (`scan_info`) | optional, cross-check |
| `%APPDATA%\PFU\ScanSnap Home\Managed\ScanSnapHome.db` (SQLite, Entity Framework) | The library: `Folder`, `Content`, `ContentFiles` (scanned documents) | no |
| `%APPDATA%\PFU\ScanSnap Home\Configs\*.config`, `*.ini` | Window sizes, options, account and Wi-Fi connection data | no (do not read: holds account fields) |

`%LOCALAPPDATA%\PFU` does not exist; `C:\ProgramData\PFU\ScanSnap\Home` holds only dictionaries
and default Quick Menu configs, no profiles. `PfuSsHome.xml` has two copies next to it
(`BackupPfuSsHome.bak`, `BackupPfuSsHome.forward`) of the same format.

## `PfuSsHome.xml`

UTF-8 with BOM. Root `ProfileRoot`; most setting elements carry the attributes
`RESTRCTION="0" SET="0"` (sic), the value is the element text.

```xml
<ProfileRoot>
  <XMLConfigMajorVersion>…</XMLConfigMajorVersion>
  <XMLConfigMinorVersion>…</XMLConfigMinorVersion>
  <Modify>…</Modify>
  <Profiles>
    <Profile>
      <ProfileID>0123456789abcdef0123456789abcdef</ProfileID>   <!-- 32 hex -->
      <ProfileName RESTRCTION="0" SET="0">Documents</ProfileName>
      <Description …>free text</Description>
      <UserName>PC-NAME</UserName>
      <UserID>…32 hex…</UserID>
      <HostName>…</HostName>
      <TemplateID>4</TemplateID>
      <ProfileIcon>7</ProfileIcon>         <!-- icon on the panel: icon_id in the scanner's list -->
      <Destination>
        <Type …>0</Type>                   <!-- 0 = save to a folder (only value seen) -->
        <Folder …>Documents</Folder>       <!-- relative: below HomeFolder; or an absolute path -->
        <RegisterToHome …>1</RegisterToHome>
        <Rename …>0</Rename>
        <SCloudConfig>…</SCloudConfig>
      </Destination>
      <PaperSize …>32769</PaperSize>
      <Continue …>1</Continue>
      <Crop …>0</Crop>
      <DocType …>1</DocType>               <!-- 1 document, 2 card, 3 receipt, 4 photo -->
      <TemporaryScanInfo>…</TemporaryScanInfo>
      <Config>
        <DocType>document</DocType>        <!-- document | card | receipt | photo -->
        <TypFN …>0</TypFN>
        <TypFNUseDate …>0</TypFNUseDate>
        <TypFNUseItem>…</TypFNUseItem>     <!-- name parts for cards and receipts -->
        <TypFNCustom …>free text</TypFNCustom>
        <TypFNDateFormat …>6</TypFNDateFormat>
        <TypFNUseTime …>0</TypFNUseTime>
        <TypFNFileCounterDigits …>3</TypFNFileCounterDigits>
        <TypFNUseFileCounter …>1</TypFNUseFileCounter>
        <Reso …>300</Reso>
        <ColMode …>0</ColMode>
        <ScanBtnSet …>0</ScanBtnSet>
        <Rotate …>1</Rotate>
        <Binding …>1</Binding>
        <BlnkSkip …>1</BlnkSkip>
        <Format …>0</Format>
        <Searchable …>1</Searchable>
        …                                  <!-- about 45 elements: OCR, Office export, passwords, … -->
      </Config>
    </Profile>
    …
  </Profiles>
  <Devices>
    <Device>
      <DeviceSerialNo>…</DeviceSerialNo>
      <DeviceName>…</DeviceName>
      <IsUseHomeProfileOrder>0</IsUseHomeProfileOrder>
      <Profiles>                           <!-- this device's profiles, in panel order -->
        <Selected>…32 hex…</Selected>      <!-- the profile chosen last -->
        <Profile>…32 hex…1</Profile>       <!-- ProfileID plus one digit (seen: 1; meaning unknown) -->
        …
      </Profiles>
    </Device>
    <ProfileSynchronizeMode>0</ProfileSynchronizeMode>
  </Devices>
</ProfileRoot>
```

### Meaning of the keys that matter

Found by comparing the five profiles on this PC with each other and with the scanner's user list
(see below). "Seen" lists the values that actually occurred.

| Key | Meaning | Seen | Confidence |
| --- | --- | --- | --- |
| `ProfileName` | Name shown in ScanSnap Home and on the panel | – | sure (equals `prof_name` on the scanner) |
| `Destination/Type` | 0 = save to a folder | 0 | sure for 0; other values (cloud, …) not seen |
| `Destination/Folder` | Save folder: a plain name means `HomeFolder\<name>`, an absolute path is used as is | both | sure (the relative folders exist below `HomeFolder` and hold the scans) |
| `Config/Reso` | dpi; 0 = automatic | 0, 300, 600 | sure (scanner list: `auto`, `superfine`, `excellent`) |
| `Config/ColMode` | 0 = automatic, 1 = colour | 0, 1 | sure for 0/1 (scanner: `auto`, `color`); gray and black/white not seen |
| `Config/ScanBtnSet` | sides: 0 = both, 1 = front only | 0, 1 | likely: matches `paper_handling` in 5 of 5 profiles, but only one is single-sided; `Binding` changed along with it (1/0) |
| `ProfileIcon` | icon on the panel: the scanner list's `icon_id` | 2, 7, 12, 15, 24 | sure (equals `icon_id` in 5 of 5) |
| `Continue` | 1 = continuous feed | 0, 1 | sure (matches `feed` `continuous`/`normal` in 5 of 5) |
| `Config/Rotate` | 1 = turn pages automatically | 0, 1 | likely |
| `Config/BlnkSkip` | 1 = remove blank pages | 1 | likely |
| `Config/Format` | file type: 0 = PDF, 1 = JPEG | 0, 1 | likely (the photo profile has 1) |
| `Config/Searchable` | 1 = searchable PDF (OCR) | 0, 1 | likely |
| `Config/Qtbl` | JPEG quality of the compression level (1 to 5) | 67, 95 | likely: 67 in all document profiles (the default level 3), 95 in the photo, card and receipt profiles; the other levels were not seen |
| `Config/TypFN` | file name: 0 = ScanSnap Home's automatic name, 1 = own rule | 0, 1 | sure for the split; see below |
| `Config/TypFNCustom`, `TypFNUseDate`, `TypFNDateFormat`, `TypFNUseTime`, `TypFNUseFileCounter`, `TypFNFileCounterDigits` | parts of the own rule: free text, date (format code), time, counter with n digits | text, 0, 6, 0, 1, 3 | the parts are clear; their order and separators in the final name are **not** verified (no file from a `TypFN = 1` profile on this PC) |
| `Crop`, `PaperSize` (32769), `CropComplex` | paper size detection and cutting | – | unclear |

Automatic names (`TypFN = 0`) look like `yyyyMMdd_<title>`: the date and the title ScanSnap Home
read from the page (or just `yyyyMMdd` when it found no title). Lectoscan cannot do that yet.

## The scanner's user list

The scanner keeps a list of users (PCs) and, per user, its profiles. ScanSnap Home writes it when
profiles change; Lectoscan reads it before pairing and stores it as a backup. Shape:

```json
{
  "conn_user": {
    "select": {"id": "<host id, 16 hex>", "kind": 1},
    "users": [{"app_ver": 1, "color_id": 2, "host_id": "<16 hex>", "icon_id": 9,
               "name": "PC-NAME", "prof_stat": 1, "scloud_user": ""}]
  },
  "profiles": [{
    "prof_id": "<32 hex>", "prof_name": "Documents", "prof_desc": "…",
    "user_id": "<32 hex>", "user_name": "PC-NAME", "host_address": "…",
    "disp_order": 1, "icon_id": 7, "color_id": 1, "classification_type": 1,
    "feed": "continuous", "feed_select": ["normal", "continuous", "…"],
    "operate_limit": 0, "scan_limit": 0, "prof_revision": 0, "prof_type": 0,
    "sdk_prof": 0, "use_default": true,
    "scan_info": [{
      "doc_type": "document",
      "color_mode": "auto", "color_mode_select": ["auto", "color", "gray", "monochrome"],
      "paper_handling": "both", "paper_handling_select": ["both", "single"],
      "resolution": "superfine",
      "resolution_select": ["auto", "normal", "fine", "superfine", "excellent"],
      "service_name": ""
    }]
  }],
  "version": 3
}
```

`profiles` only lists the profiles of the user selected on the panel at that moment (empty while
Lectoscan is selected). The list has no folders and no file names: those exist only on the PC.

**Link between both:** `ProfileID` = `prof_id`, `UserID` = `user_id`, `ProfileName` = `prof_name`
(checked for all five profiles). `resolution` names: `normal` 150, `fine` 200, `superfine` 300,
`excellent` 600 dpi (ScanSnap's colour/gray levels; only `auto`, `superfine`, `excellent` were seen
here, consistent with `Reso` 0/300/600).

## Mapping to Lectoscan's settings

| Lectoscan (`settings.json`) | From ScanSnap Home | Rule |
| --- | --- | --- |
| `folder` | `Destination/Folder` (+ `HomeFolder`) | only when `Destination/Type` = 0; relative → `HomeFolder\<Folder>` |
| `name_pattern` | `TypFN*` | `TypFN = 1`: text + `{datum}` / `{zeit}` / `{nr}` as switched on, once the order is verified; `TypFN = 0`: keep Lectoscan's pattern and say so |
| `dpi` | `resolution` (scanner) or `Reso` | 150 → 150, 200 → 300 (Lectoscan has no 200), 300 → 300, 600 → 600, automatic → 300 |
| `color` | `Config/ColMode` | 0 → `auto` (Lectoscan decides per page), 1 → `color`, 2 → `gray` and 3 → `black_white` (both guessed, with a note); anything else → `color` with a note |
| `duplex` | `paper_handling` (scanner) or `ScanBtnSet` | `both` / 0 → true, `single` / 1 → false |
| `auto_rotate` | `Config/Rotate` | 1 → true (likely meaning) |
| `file_size` (per profile) | `Config/Qtbl` | 90 and up → highest, 75-89 → high, 60-74 → normal, 45-59 → small, below → smallest |
| `panel_icon` (per profile) | `ProfileIcon` | the number as is (1 to 30); missing or anything else → 7 (document) |
| `crop`, `after_button`, `autostart` | – | no safe counterpart; keep |

Not taken over: blank page removal, document types (card, receipt, photo), JPEG output, OCR and
Office export, cloud destinations, passwords.

## Proposal for an import in Lectoscan

1. Windows only (ScanSnap Home for Mac was not examined; there is none for Linux).
2. Read `PfuSsHome.xml` read-only and shared (ScanSnap Home may run), parse it with a small XML
   parser without external entities; read `HomeFolder` from `HKCU`. Never write either.
3. If `backups/benutzerliste-*.json` from pairing exist, take `resolution` and `paper_handling`
   from the newest one by `prof_id` (the scanner's own words), else the XML codes.
4. Show the profiles (name, folder, dpi, sides); the user picks one; then the same confirmation as
   for a backup ("Jetzige Einstellungen ersetzen") and `set_settings`.
5. Later, if Lectoscan gets several profiles, take all of them; the quick choices in the main window
   (Dokument, Foto, Einseitig) could then come from the ScanSnap Home profiles.

Not built yet because the order of the parts in own file name rules is unverified, the XML key
for the sides rests on a single single-sided profile, and ScanSnap Home has several profiles while
Lectoscan has one set of settings, so a picker is needed first. One test profile with an own name
rule (scanned once) and one more single-sided profile would settle the open codes.
