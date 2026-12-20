# What ScanSnap users hate and wish for

Research notes from 2026-12-13. The question: what do real ScanSnap owners complain about, what do they
ask for, and what would make them switch to Lectoscan? Short quotes with links, grouped into themes,
ranked at the end. A second pass the same day used a real browser for the sites that had blocked plain
fetching (Reddit, Amazon, Best Buy, the Evernote forum, MacRumors, ifun.de, US/UK App Store). Its
results are merged into the themes below; what was read where is listed in
[Sources added with a browser](#sources-added-with-a-browser-2026-12-13).

Related notes: what ScanSnap Home can do is in [`scansnap-home-features.md`](scansnap-home-features.md),
and which other models Lectoscan could drive is in [`scanners-scansnap-wifi.md`](scanners-scansnap-wifi.md).

## Method and limits

- **Sources read:** Hacker News comments (Algolia API), MPU Talk and TidBITS Talk forums, Michael Tsai's
  blog and its comments, App Store reviews of the mobile ScanSnap Home app (German and Canadian
  storefront feeds; the US and UK feeds came back empty), the justuseapp review mirror, GitHub issues
  and READMEs of NAPS2, paperless-ngx and about 20 independent ScanSnap projects, the German
  "Digitalisierung mit Kopf" forum, administrator.de, German comparison blogs, and PFU/Ricoh FAQ pages
  for facts (dates, feature limits).
- **Browser pass (same day):** about 26 Reddit threads (r/ScanSnap, r/Paperlessngx, r/linux, r/homelab,
  r/macapps), the reviews visible without sign-in on five Amazon.de product pages, three Best Buy
  pages, four Evernote forum threads, four ifun.de articles with their comments, one MacRumors thread
  and the US/UK App Store review pages. Details and per-site results are in the last section.
- **Still not reachable:** amazon.com (error page on search, "continue shopping" bot page on product
  pages), Newegg and the MacRumors forum search (Cloudflare bot check; single MacRumors threads do
  open), the full Amazon review lists (sign-in required), and old.reddit.com (sends you to the login
  page; www.reddit.com works). No captcha or sign-in was attempted. One retail finding (Newegg) still
  comes from a search-engine summary and is marked as such.
- **Reddit skews the picture differently than the first pass:** it adds many 2024-2026 posts about
  updates that break working setups, Wi-Fi resets and people hunting for old ScanSnap Manager
  installers. Retail reviews visible without sign-in are mostly positive (they are the "top" reviews,
  often written in the first weeks). Paperless and self-hosting threads mention ScanSnap less than
  expected; many of those users simply buy an Epson or Brother that scans to a share.
- **"Frequency"** is the number of independent mentions I found (posts, reviews, issues, projects),
  not a survey. Labels: **very common** = 20+, **common** = 10-20, **recurring** = 5-10, **occasional**
  = under 5. Many complaints are from 2018-2021 (the ScanSnap Manager to ScanSnap Home switch).
  Where PFU has fixed something since, I say so.
- Quotes are kept short and are verbatim. German quotes stay in German. Links point to the thread or
  item, not to people.

## Summary: top pain points

After the browser pass. The number in brackets is the rank before it.

| # | Pain point | Frequency | One link |
| --- | --- | --- | --- |
| 1 (1) | Older models dropped or crippled (iX500 Wi-Fi, S1300/S1500, Manager discontinued, old installers pulled) | very common (45+) | [r/ScanSnap: Manager installers taken down](https://www.reddit.com/r/ScanSnap/comments/1gmylrc/psa_installation_files_for_all_scansnap_manager/) |
| 2 (3) | Wi-Fi: scanner not found, drops, needs power-cycling, breaks after updates | very common (35+) | [r/ScanSnap: "I hate to have to reset the scanner every time"](https://www.reddit.com/r/ScanSnap/comments/1wu4eo4/ix1600_keeps_getting_stuck_with_yellow_exclamation/) |
| 3 (2) | No Linux support (no driver, no button, no OCR pipeline) | very common (35+, incl. ~20 DIY projects) | [HN: "isn't a well-known, integrated tool for this on Linux"](https://news.ycombinator.com/item?id=44929050) |
| 4 (4) | Bloated, slow software that wants to own your files ("I just want the scanner to scan") | very common (28+) | [r/ScanSnap: "software is complete trash"](https://www.reddit.com/r/ScanSnap/comments/1lobcth/scansnap_home_vs_scansnap_organizer_what_an/) |
| 5 (8) | Updates that break a working setup: OS releases, firmware, no way back; nagging update flow | very common (25+) | [r/ScanSnap: "Firmware bricked my scanner"](https://www.reddit.com/r/ScanSnap/comments/1rsztxm/scansnap_home_broken_after_last_update/) |
| 6 (7) | ScanSnap Manager to ScanSnap Home: lost features, "Manager was better", the two can't coexist | very common (25+) | [r/ScanSnap: hunting old Organizer/Manager installers](https://www.reddit.com/r/ScanSnap/comments/1flvr8e/scansnap_manager_organizer_software/) |
| 7 (6) | No good path to NAS/SMB/Paperless without a PC; direct-to-share loses OCR, names, splitting | very common (25) | [r/ScanSnap: iX2500 network folder "nerfed"](https://www.reddit.com/r/ScanSnap/comments/1oto70z/ix2500_direct_saving_to_network_folder_is_now/) |
| 8 (9) | Forced cloud / can't pick own storage (iCloud, WebDAV, NAS) | very common (23) | [App Store DE reviews](https://apps.apple.com/de/app/scansnap-home/id6447339688) |
| 9 (5) | Account, licence, one-computer limit (licence fixed in 2.10, library still on one PC) | common (18) | [MPU iX1600 thread](https://talk.macpowerusers.com/t/scansnap-ix1600/26884) |
| 10 (10) | Reliability: crashes mid-scan, stuck "Image processing", silent OCR failures, lost files | common (15) | [MPU post 77: "crashes and the scan stops midway"](https://talk.macpowerusers.com/t/does-anyone-use-scansnap-home-software/8582?page=4) |

Close behind: OCR (slow, poor, fails silently, 14), the alternatives and their gaps (12), file naming
(11), several users or PCs on one scanner (11), receipts and business cards.

What moved: updates and firmware breakage jumped from 8th to 5th (Reddit is full of 2025-2026 cases),
the Manager-to-Home loss grew from 12 to 25+ mentions, and Wi-Fi passed Linux. Account and licence
fell back, because recent posts are about the one-PC library, not activation.

---

## Themes

### 1. Older models abandoned, forced upgrades

**Frequency: very common (45+; 30+ before the browser pass).** Biggest single source of anger in
2023-2026 reviews.

What happened (facts from PFU): ScanSnap Manager was discontinued on 2024-11-07 and installing
ScanSnap Home removes it ([PFU FAQ](https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/41328515198233)).
The ScanSnap Connect Application for iOS/Android, which gave the iX500 Wi-Fi scanning to phones, ended in
2025 ([PFU notice](https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/42136433229593-Notice-of-end-of-provision-and-support-for-ScanSnap-Connect-Application-for-iOS-Android)).
CardMinder ended on 2023-11-30 ([PFU FAQ](https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/38341306681625-Can-I-download-CardMinder)).
The mobile ScanSnap Home app does not support the iX500.

Voices:
- 11 of the 46 critical German App Store reviews are about the iX500 alone: "Ich kann mein IX500 nicht
  mehr mit Handy benutzen!", "Soll ich mir alle 2 Jahre ein neues Gerät kaufen",
  "Mein ix500 funktioniert einwandfrei." ([App Store DE](https://apps.apple.com/de/app/scansnap-home/id6447339688))
- Canadian store: "intentionally doesn't support any prior scanner they have produced"
  ([App Store CA](https://apps.apple.com/ca/app/scansnap-home/id6447339688))
- "I have no faith in Fujitsu [that] they would support my iX500." ([HN](https://news.ycombinator.com/item?id=45759248))
- "I now must pay a 3rd party $100 for drivers" ([HN](https://news.ycombinator.com/item?id=21561420))
- AirScap exists because ScanSnap Home "does not support the iX500 and there is no way left to scan
  wirelessly" (translated from the Japanese README, [AirScap](https://github.com/mzyy94/AirScap))
- MPU 2021: "Fujitsu dropped support for a number of old scanners"
  ([MPU](https://talk.macpowerusers.com/t/scansnap-ix1600/26884))
- Reddit 2024 (54 points, 41 comments): S1300/S1500 owners pass around archived ScanSnap Manager
  installers. "why would I invest in another ScanSnap product, knowing that in a few years they will
  EOL the software" and "a big difference in 'not supported' between 'no updates anymore' and 'active
  withdrawal of support and software downloads'" ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1gmylrc/psa_installation_files_for_all_scansnap_manager/))
- iX500 cloud scanning stopped in April 2026 until a firmware update over USB: "I will NOT be buying
  Ricoh to replace this brick!" ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1sscnqr/ix500_no_more_purple_light_no_longer_able_to_use/));
  "I have an old ix500 and its still working great." (top comment, [r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1xx1c7x/document_scanners/))
- iX100 owners now ask third-party clients for support ([scansnack 0.4 thread](https://www.reddit.com/r/ScanSnap/comments/1xl2y2t/scansnack_040_ix500_beta_support/)).
- Mixed fleets: ScanSnap Home "refuses to install and work in parallel with SSM. We have a bunch of
  older scansnaps at different houses/offices" ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1lslmmz/ix2500_differences_from_ix1600/))
- German: "mein ScanSnap Scanner wurde von heute auf morgen zum Elektroschrott"
  ([ifun.de 2023](https://www.ifun.de/scansnap-manager-wird-endgueltig-abgeloest-211807/)); "Ist ja jedes
  Mal ein „Bibbern“, ob der iX1500 noch unterstützt wird." ([ifun.de 2026](https://www.ifun.de/scanner-software-scansnap-home-fuer-apple-prozessoren-optimiert-275467/))
- A company with several iX500 Evernote Editions ("to the tune of $500 each") got stuck because the
  old software and the conversion tool were gone ([Evernote forum](https://discussion.evernote.com/forums/topic/140661-i-need-scansnap-manager-evernote-edition-software-and-its-not-listed-for-download-its-required-for-firmware-update-of-evernote-scansnap-scanner/)).
- Amazon.de (iX1500): "I was forced to replace my S510M SnapScan due to the iOS update to Catalina"
  ([review](https://www.amazon.de/gp/customer-reviews/RBPNYWOQKCSUS))

The GitHub evidence is strong: at least seven independent projects bring the **iX500 back to Wi-Fi**
or to Linux (scansnack, AirScap, ix500-netscan, bramheerink/scansnap, scannerserver, ferriscan,
snaphatch), and two native macOS apps revive S1300/S1500 over USB (holgerkrupp/Scan, Cendatur).

**What wins them:** support for the abandoned Wi-Fi models (iX500, iX1500, iX100, iX1300) with the
same app, and a public promise that a model is never dropped. One app that drives old and new models
side by side, because ScanSnap Home and ScanSnap Manager can't be installed together. Lectoscan's
backend plan in the roadmap covers exactly this.

### 2. Linux (and "no vendor software at all")

**Frequency: very common (35+; 30+ before).** Every Paperless/self-hosted thread has it.

- "The fact that there isn't a well-known, integrated tool for this on Linux seems suspicious."
  ([HN](https://news.ycombinator.com/item?id=44929050))
- "I couldn't find any equivalent to the Fujitsu software to do things like auto-rotate"
  ([HN](https://news.ycombinator.com/item?id=30801053))
- "it didn't have all the software goodies (auto-straighten, OCR etc.)" ([HN](https://news.ycombinator.com/item?id=28371091))
- "The worst part was dealing with SANE and finding linux drivers for my scanner."
  ([HN](https://news.ycombinator.com/item?id=37801214))
- "the ix500 does not play nicely with linux." ([HN](https://news.ycombinator.com/item?id=10377880))
- "There is no equivalent to "ScanSnap home" for Linux." ([paperless-ngx #5042](https://github.com/paperless-ngx/paperless-ngx/discussions/5042))
- "Fujitsu/Ricoh bietet keinen nativen SANE-Treiber an." ([darkwolfcave.de](https://darkwolfcave.de/dokumentenscanner-paperless-ngx-vergleich/))
- People go as far as running ScanSnap Home in Wine. The installer script lists what breaks without
  tweaks: "windows stay empty ... text recognition crashes, and the scan window freezes"
  ([scansnaphome-wine-installer](https://github.com/meismann/scansnaphome-wine-installer)).
- The snaphatch author moved to Linux and found "there was no ScanSnap Home for Linux, so the scanner's
  button did nothing." ([snaphatch](https://github.com/allardvdb/snaphatch))
- iX1600 on Zorin Linux: "I can't for the life of me get it to work", so the owner scans to Google
  Drive instead. Profiles have to be set "with the Windows software once", the Android app "allows
  only basic operations", and one user "sold it because of exact this" and bought an Epson
  ([r/Paperlessngx 2026](https://www.reddit.com/r/Paperlessngx/comments/1qlrl0d/scansnap_ix1600_questions_with_linux/)).
- "I would welcome a serious solution that makes searchable PDFs" (reply to a browser-based Linux
  scan tool, [r/ScanSnap 2023](https://www.reddit.com/r/ScanSnap/comments/122sy7g/scansnap_on_linux/))
- "Die Netzwerkfunktionalität hat der Scanner nur unter Windows, ich habe Linux am Start."
  ([Amazon.de iX1600 review](https://www.amazon.de/gp/customer-reviews/RPUPFKEKTWCP0))
- r/linux wants a scan tool with built-in OCR "without relying on separate programs or extra steps";
  NAPS2 is the top answer ([r/linux](https://www.reddit.com/r/linux/comments/1p7gnru/looking_for_a_linux_scan_tool_with_builtin_ocr/)).
- Headless demand: a Docker "scan-station" for old Fujitsu USB scanners with "a fully functioning scan
  button" ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1m2oi9e/scansnap_headless_scanning_station/)).

Count of DIY projects found that exist mainly because of this: about 20 (scansnack, panelbeater,
snaphatch, scannerserver, AirScap, ix500-netscan, ferriscan, scanmole, MelonBerry, Scansnap-Pi,
omarchy-scansnap, scanman, scan-station, fujitsu-ix1300-scan-on-button, linux-snapscan-wifi,
bramheerink/scansnap, Scansnap-ix500-Linux, scansnap-firmware, the Wine installer). Most have under 50
stars and support one model. **Nobody has won this niche yet**, but one project is now visible:
scansnack (open source, Wi-Fi, macOS first) got 44 points and 21 comments for its launch post in
October 2026, added iX500 beta support in 0.4 and in-app error reports in 0.6. Its testers so far
report errors on iX1500, iX500 and iX100 ([launch](https://www.reddit.com/r/ScanSnap/comments/1xj04rk/open_source_scansnap_home_alternative_with_wifi/),
[0.4](https://www.reddit.com/r/ScanSnap/comments/1xl2y2t/scansnack_040_ix500_beta_support/)).

**What wins them:** a real Linux desktop app plus a headless mode (systemd service or container) that
does what ScanSnap Home did on the PC: button works, deskew, rotate, blank pages out, searchable PDF,
filed where they want. Linux users care most about the button and the processing, much less about a
library.

### 3. Wi-Fi: not found, dropped, broken by updates

**Frequency: very common (35+; 25+ before).** PFU's own FAQ has a whole category for it ("Connecting
to the ScanSnap Takes Time/the ScanSnap Is Cut Off Frequently").

- "the ScanSnap Home app refuses to recognise the iX500 via WiFi" ... "Scanner gone from the network
  again." ([MPU 2018-2020](https://talk.macpowerusers.com/t/scansnap-home-and-ix500-fails-to-connect-to-wifi-when-working-fine-before/9897))
- 2025 again: "the moment I unplug the USB cable, I get the "disconnected" error" / "The light is
  blue, but the software doesn't see it." ([MPU 2025](https://talk.macpowerusers.com/t/has-anyones-scansnap-wireless-function-just-stopped/40392))
- "Often the device can't find my laptop on the network." ([mjtsai.com comments](https://mjtsai.com/blog/2024/07/11/ricoh-scansnap-ix1600/))
- iX1600 lost Wi-Fi after macOS Sequoia; the fix was a hidden "Local Network" permission
  ([Apple Community](https://discussions.apple.com/thread/255777188), [PFU FAQ](https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/38377796005785-ScanSnap-Home-does-not-work-properly-macOS-Sequoia-15)).
- iX1600 "keeps disconnecting after computer sleep or restart" ([techbabble](https://techbabble.co.uk/2026/02/25/scansnap-ix1600-keeps-disconnecting-after-computer-sleep-or-restart/))
- App Store: 7 of 46 German and 2 of 5 Canadian critical reviews: "Findet die App den Scanner natürlich
  nicht.", "Seit dem Update verbindet sich mein Scanner nicht mehr". One asks for manual IP entry:
  "The mobile app has nowhere to input this" ([justuseapp mirror](https://justuseapp.com/en/app/6447339688/scansnap-home/reviews)).
- Windows offices: "Die Verbindung geht verloren nach mehreren PC Neustarts geht es wieder."
  ([administrator.de](https://administrator.de/forum/gehaeufte-scansnap-fehler-1786535795.html))
- Setup friction: "The need for a USB cable to set up the WiFi connection is another PIA."
  ([mjtsai.com comments](https://mjtsai.com/blog/2024/07/11/ricoh-scansnap-ix1600/)); iX1600/iX1500 do
  not join WPA3 networks ([PFU FAQ](https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/35137824823193-ScanSnap-iX2500-iX1600-iX1500-is-not-wirelessly-connected-to-my-computer)).
- Router multicast filtering silently breaks discovery (UniFi "Block LAN to WLAN Multicast" fix in the
  MPU iX500 thread above).
- Reddit 2026, iX1600 with a Mac: the scanner "would refuse to "see" the Mac", only a Mac reboot
  helps ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1qogjqk/ix1600_wireless_performance_with_mac_severely/));
  "I hate to have to reset the scanner every time I want to use it." / "Image processing hangs,
  failing to connect, just freezing." ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1wu4eo4/ix1600_keeps_getting_stuck_with_yellow_exclamation/))
- "I could never get Scansnap home to work wirelessly with my ix500, even after completing the wireless
  setup over USB." and "I've never got it to work via wifi." ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1vylc3a/ix500_no_connection_solved_yet/))
- US App Store: "this reminds me of life back when networking issues could eat up days of your life"
  (graphics studio), "could not find our ix500 on our home network", "Would be 5 star if scanner can
  remember to reconnect to different wifi networks" ([App Store US](https://apps.apple.com/us/app/scansnap-home-scan-pdf-ocr/id6447339688?see-all=reviews))
- New router, same password: the iX1300 sees the network but won't join ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1tf6b0c/ix1300_wont_connect_to_wifi_and_the_usb/)).
  Another iX1300 owner found it ignores 2.4 GHz channels 12 and 13 ([Amazon.de review](https://www.amazon.de/gp/customer-reviews/R3MQN0ET55Z2XP)).
- A firmware update "hat ... gleich 2 iX1600er zerstört… plötzlich kein WLAN mehr"
  ([ifun.de comments](https://www.ifun.de/scansnap-cloud-aenderungen-erzwingen-software-update-276645/)).

**What wins them:** connection that heals itself after scanner sleep, PC standby and router restarts
without user action; a fixed IP option and a "test connection" that says *why* it fails (wrong
subnet, multicast blocked, scanner busy with another PC, other user selected on the panel); no USB
cable needed. Lectoscan already remembers the last address and takes `--ip`. The open TODO tests
(standby, router restart, scanner off/on) are exactly the ones users fail at.

### 4. Bloat, clutter, "it wants to manage my files"

**Frequency: very common (28+; 20+ before).**

- "I just want the scanner to…erm…scan." ([MPU](https://talk.macpowerusers.com/t/scansnap-ix1600/26884))
- "the software needed to use it is some of the absolutely worst software I've ever seen."
  ([HN](https://news.ycombinator.com/item?id=12481769)); "horribly bloated"
  ([HN](https://news.ycombinator.com/item?id=12483834)); background apps and upsell
  ([HN](https://news.ycombinator.com/item?id=21879978))
- "The new ScanSnap Home software is ugly and awkward" ([mjtsai.com](https://mjtsai.com/blog/2024/07/11/ricoh-scansnap-ix1600/));
  "super annoying. I do not need most of the features." (same page, comments)
- "I don't like the new 'file manager'", "the file manager just gets in the way", "I can't truly quit
  the 64-bit software", "There is no reason for ScanSnap Home to keep running."
  ([MPU page 4](https://talk.macpowerusers.com/t/does-anyone-use-scansnap-home-software/8582?page=4))
- "it is not obvious where my documents are being stored"
  ([MPU page 1](https://talk.macpowerusers.com/t/does-anyone-use-scansnap-home-software/8582))
- Users write Hazel rules to move files out of the folder ScanSnap Home watches; moving files in
  Explorer/Finder makes ScanSnap Home lose them ([PFU FAQ](https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/46174058072857-I-cannot-see-an-image-with-The-file-has-been-removed-or-renamed-by-the-operator-outside-ScanSnap-home-software-and-cannot-be-located-by-ScanSnap-home)).
- "Viel unnützes Zeugs, nur die einfachsten Dinge werden nicht geliefert."
  ([App Store DE](https://apps.apple.com/de/app/scansnap-home/id6447339688))
- Newegg (via search summary): "Great scanner, horrible software", and a simplex scan went from one
  right-click to several menu steps.
- IT side: the installer has no working silent switch, so it can't go into winget
  ([winget-pkgs #101044](https://github.com/microsoft/winget-pkgs/issues/101044)).
- An office leaving ScanSnap Manager/Organizer: importing 15,000 PDFs "took roughly 11 hours", a
  folder refresh "now takes 5-15 minutes", the list view is greyed out: "destroyed our company's
  workflow" ([r/ScanSnap 2024](https://www.reddit.com/r/ScanSnap/comments/1b8s7ij/alternatives_to_scansnap_home/))
- "importing all of my scanned documents took more than 14 hours" ... "The scanner itself is better but
  the software is complete trash!" ([r/ScanSnap 2025](https://www.reddit.com/r/ScanSnap/comments/1lobcth/scansnap_home_vs_scansnap_organizer_what_an/))
- The mobile app keeps scans inside the app; after 3,000 family photos: "it isn't really saving the
  images to my tablet!! It's HIDING them" ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1u6vzaj/scansnap_home/))
- "Würde gerne von ScanSnap Home weg weil das auch so viel Speicher frisst (um 1GB)"
  ([ifun.de](https://www.ifun.de/scansnap-home-macht-probleme-unter-macos-27-289028/)); "die Hardware ist
  super, die Software war zuletzt wieder eine Zumutung!" ([ifun.de](https://www.ifun.de/scanner-software-scansnap-home-fuer-apple-prozessoren-optimiert-275467/))
- Office review: the keyword list is unsorted, so it fills with "Versicherung", "Versicherng" and other
  typos; "man sucht meist von Hand, weil das schneller geht als die UI" ([Amazon.de iX1300 review](https://www.amazon.de/gp/customer-reviews/R282MDEY0U4FUF))
- "I find it intrudes into the scanning process more than the Manager software did."
  ([Evernote forum](https://discussion.evernote.com/forums/topic/146585-scansnap-manager-support-ends-october-2024/))
- What they miss: "The old ScanSnap Manager software was great. It hung out in the taskbar, and when I
  scanned, the only prompt I had was where to save the file." ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1lobcth/scansnap_home_vs_scansnap_organizer_what_an/))
- Counter-voice, to be fair: professional reviews (TechGearLab, PCMag, ITPro) like ScanSnap Home, and
  one MPU user measured "no CPU when not scanning and only 100MB of RAM". The reviews visible without
  sign-in on Amazon.de and Best Buy are mostly positive too ("Die Software ist sehr umfangreich,
  trotzdem intuitiv bedienbar", [Amazon.de iX1600](https://www.amazon.de/gp/customer-reviews/R3NG6PVARPFNM2);
  iX500 at Best Buy: 4.9 of 5 from 164 reviews, none below 3 stars, mostly from the ScanSnap Manager
  years). Retail reviews come in the first weeks, forum posts when something breaks. The anger is about
  workflow and control, less about raw resource use.

**What wins them:** a small app that saves plain files into the user's folders and then gets out of
the way; no library database that breaks when files move; a scan in one click or one button press.
Lectoscan's 4.2 MiB per-user installer, tray mode and "save to folder" design hit this directly; keep
the "recent scans list" lean, never a database. "Works like the old ScanSnap Manager: sits in the
tray, asks only where to save" is a pitch these users understand at once.

### 5. Account, licence, one computer

**Frequency: common (18; 15+ before), mostly 2018-2023 for the licence, 2024-2026 for the one-PC
library.** PFU dropped activation in ScanSnap Home 2.10, and since
then there's no device limit ([PFU FAQ](https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/12926912174873-How-many-computers-can-I-install-the-software-that-comes-with-my-ScanSnap)).
The distrust is still there.

- "the entire sign-in/account creation/license requirement is a needless complication for most of us"
  ([MPU](https://talk.macpowerusers.com/t/does-anyone-use-scansnap-home-software/8582))
- "it's positively asinine that a scanning device would be tied to an individual piece of hardware."
  ([MPU](https://talk.macpowerusers.com/t/scansnap-ix1600/26884))
- "I can no longer use the software without signing in." ([MPU](https://talk.macpowerusers.com/t/scansnap-home-and-ix500-fails-to-connect-to-wifi-when-working-fine-before/9897))
- "Has SS Home now become a user-friendly app without the onerous licensing policies?"
  ([MPU 2023](https://talk.macpowerusers.com/t/scansnap-notification-driving-me-crazy/34471))
- "I need the scanner to be accessed by all hardware." / "I can't use both my PC and my Mac with my
  IX500" (MPU threads above)
- Account sign-in troubles still exist in the mobile app: "I reset the password six times."
  ([justuseapp mirror](https://justuseapp.com/en/app/6447339688/scansnap-home/reviews))
- An office iX500 stayed "registered to a different computer" after a PC upgrade; they were "unable to
  unregister" and looked at buying a new scanner ([r/ScanSnap 2026](https://www.reddit.com/r/ScanSnap/comments/1xl2y2t/scansnack_040_ix500_beta_support/)).
- The library lives on one PC ("genau einen PC"), so a small office runs ScanSnap Home in a VM that
  everyone reaches over Remote Desktop ([Amazon.de iX1300 review](https://www.amazon.de/gp/customer-reviews/R282MDEY0U4FUF)).
- "Can't get two users on the same computer using this and sharing the same storage sub directory"
  ([App Store US](https://apps.apple.com/us/app/scansnap-home-scan-pdf-ocr/id6447339688?see-all=reviews))

**What wins them:** "no account, ever, no internet needed" stated on the first screen, and
painless multi-PC use (several PCs paired, the panel picks who gets the scan). Lectoscan already has
no account and a backup/restore for moving to a new PC. Using several PCs at once means one panel
user per PC. Make that a feature, not a footnote.

### 6. NAS, SMB and folder workflows

**Frequency: very common (25; 15+ before).**

The key fact users run into: the iX1600 can save **directly** to an SMB share, but then it can't make
a searchable PDF, rotate automatically, name files or combine pages ([PFU FAQ: PC vs network folder](https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/48773703467033-What-are-the-differences-between-saving-scan-data-through-a-PC-and-directly-to-a-network-folder)).
For good output a PC with ScanSnap Home still has to run. The iX500 and iX1500 can't scan to SMB at all.

- "I'm suffering for no SMB support." ... "a convoluted SnapScan Online -> Google Drive -> rclone ->
  Paperless" ([HN](https://news.ycombinator.com/item?id=38461338)); "had cloud support but not local SMB."
  ([HN](https://news.ycombinator.com/item?id=45707537))
- "The only downside being that I need a computer to scan in full quality." ([paperless-ngx #2773](https://github.com/paperless-ngx/paperless-ngx/discussions/2773))
- iX2500: "it is not possible at all to configure any kind of network drive (yet)."
  ([paperless-ngx #5042](https://github.com/paperless-ngx/paperless-ngx/discussions/5042))
- The scan-to-folder path "requires a ScanSnap Home client running somewhere on the network"
  ([budgethomelab](https://budgethomelab.com/guides/paperless-ngx-scanner-workflow/))
- "I had to configure the scanner using the Windows app to add the SMB details." ([Lemmy](https://lemmy.securitycafe.ca/post/235966/402770))
- German iX1600 owner: access errors to a Synology share until SMB settings were changed; the
  advice in the thread was to enable **SMB 1.0** on the scanner ([Digitalisierung mit Kopf](https://forum.digitalisierung-mit-kopf.de/t/scanner-ix1600-per-smb-anbinden/418))
- "It seems that I can't 'Scan to Paperless' and 'Scan to Folder' simultaneously."
  ([MPU post 74](https://talk.macpowerusers.com/t/does-anyone-use-scansnap-home-software/8582?page=4))
- App Store wishes: "Ich finde kein „Scan to NAS“", "als Cloudspeicher eine WebDAV Verbindung"
  ([App Store DE](https://apps.apple.com/de/app/scansnap-home/id6447339688))
- iX2500 at launch: "The worst thing is, SMB ist not supported, what bad upgrade." and no custom cloud
  "like, webdav" ([r/ScanSnap 2025](https://www.reddit.com/r/ScanSnap/comments/1lslmmz/ix2500_differences_from_ix1600/)).
  SMB came by firmware in late 2025, but direct-to-share can't split a stack "and save them as
  separate PDF files"; support called it "not possible". The poster needs "50+ single sheets" as
  separate PDFs for a Paperless consume folder ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1oto70z/ix2500_direct_saving_to_network_folder_is_now/)).
- iX1600 direct to NAS: "no empty page skipping no multiple page scan detection"
  ([r/Paperlessngx](https://www.reddit.com/r/Paperlessngx/comments/1ggmpax/scanner_review_fuji_snapscan_ix1600_vs_brother/))
- iX2500 owner happy with network folder + Paperless "weil man den Computer nicht starten muss", but
  the automatic names don't apply: "Das funktioniert aber nicht, wenn man in einen Netzwerkordner
  scannt" ([Amazon.de review](https://www.amazon.de/gp/customer-reviews/R2QK3ULC93EY79))
- iX1600, 1 star: scan to e-mail and scan to network folder both end with "werde aufgefordert zum PC
  zu gehen"; "Das Teil ist für knapp 500 Euro brutto einfach nicht zeitgemäß." ([Amazon.de review](https://www.amazon.de/gp/customer-reviews/R1S4WEWK142UDR))
- iX1300: "kein SMB oder WebDAV" ... "Ein simples Firmware Update könnte SMB freischalten"
  ([Amazon.de review](https://www.amazon.de/gp/customer-reviews/R282MDEY0U4FUF))
- Workarounds: scan to Google Drive, then a script copies to the NAS, and the wish to "skip the middle
  man" ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1xj04rk/open_source_scansnap_home_alternative_with_wifi/));
  a German reader asks for IONOS HiDrive (WebDAV) as a target ([ifun.de](https://www.ifun.de/scansnap-cloud-aenderungen-erzwingen-software-update-276645/)).

**What wins them:** processed output (searchable PDF, rotated, named) delivered to SMB/NAS, WebDAV
or a Paperless consume folder, from an always-on machine (Linux service, Raspberry Pi, NAS container),
so no desktop PC has to run. Everything that works for a local folder must work for the share too:
one PDF per sheet, blank pages out, double-feed detection, file names. Write atomically (temp file,
then rename) so Paperless never reads a half file. Lectoscan keeps pages when the NAS is gone and lets you save again; say so loudly.

### 7. Paperless-ngx integration

**Frequency: common (16; 12 before).** Reddit added less than expected: many Paperless users skip
ScanSnap and buy a scanner that writes to a share by itself.

- snaphatch, AirScap, ix500-netscan, scannerserver and Scansnap-Pi all exist to put a ScanSnap scan
  into Paperless or Nextcloud. Their issue trackers show what matters: "Write to the consume folder
  atomically", "Confirm that Paperless consumed the document (task status)" ([snaphatch issues](https://github.com/allardvdb/snaphatch/issues)),
  a "completion marker and atomic publish" ([AirScap #2](https://github.com/mzyy94/AirScap/issues/2)),
  switching between Paperless and folder output ([AirScap #3](https://github.com/mzyy94/AirScap/issues/3)).
- Paperless itself fails on files a scanner is still writing: "it takes too long to finish saving the
  file, paperless fails to consume it" ([paperless-ngx #3235](https://github.com/paperless-ngx/paperless-ngx/discussions/3235)).
- Paperless users ask Paperless to collate front/back pairs and auto-rotate receipts
  ([#14272](https://github.com/paperless-ngx/paperless-ngx/discussions/14272), [#4536](https://github.com/paperless-ngx/paperless-ngx/discussions/4536)):
  work the scan app should have done.
- "it does not send explicitly documents in https://" (iX1600, [#2773](https://github.com/paperless-ngx/paperless-ngx/discussions/2773))
- Positive case for comparison: iX1600 + Samba share "Fast, easy" ([HN](https://news.ycombinator.com/item?id=38460272)).
- Top wish under the scansnack launch: "run this on a server so you can scan without a computer (like
  ScanSnap Cloud but fully in your control). Bonus for aninterface with Paperless-NGX."
  ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1xj04rk/open_source_scansnap_home_alternative_with_wifi/))
- The rival here is hardware, not software: "Best choice for paperless-ngx imho is Epson ES-580W,
  especially if you want headless NAS functionality" ([r/Paperlessngx](https://www.reddit.com/r/Paperlessngx/comments/1ggmpax/scanner_review_fuji_snapscan_ix1600_vs_brother/));
  "Now happy with Epson ES500-W ... send your scans directly to the incoming folder of paperlessngx"
  ([r/Paperlessngx](https://www.reddit.com/r/Paperlessngx/comments/1qlrl0d/scansnap_ix1600_questions_with_linux/)).

**What wins them:** a built-in "Paperless-ngx" target (API upload with token, or consume folder),
with an upload result shown in the app, tags/correspondent preset per profile, and QR/barcode
separator sheets. Hand Paperless clean, rotated, deskewed PDFs. Whether Lectoscan or Paperless runs OCR
should be the user's choice, so Paperless doesn't redo the work.

### 8. ScanSnap Manager to ScanSnap Home migration

**Frequency: very common (25+; 12 before).** Reddit has whole threads where people swap archived
ScanSnap Manager and Organizer installers (Mega links, the Internet Archive) to undo the switch.

- TidBITS 2020: "Lots of people have been complaining about ScanSnap Home" ... "Complaints center
  around its lack of features in comparison to the older ScanSnap Manager." ([TidBITS](https://tidbits.com/2020/07/27/surprise-fujitsu-releases-64-bit-scansnap-manager-for-older-scanners/))
- "It looks like it didn't convert my scanning profiles correctly." / "Home does not convert profiles
  well and you need to set each up manually." ([MPU page 4](https://talk.macpowerusers.com/t/does-anyone-use-scansnap-home-software/8582?page=4))
- Missing "Scan to Print" for receipts (same page); missing "reverse page order" and a lost text layer
  (Fujitsu forum DE, via search summary).
- Wanted from the old software, in a new app's tracker: a separate target folder per profile and direct
  e-mail, "Beides waren Funktionen in der ursprünglichen ScanSnap Software." ([Scan #77](https://github.com/holgerkrupp/Scan/issues/77))
- ScanSnap Home v3 (2025) removed the profile list from the macOS menu bar: "Switching profile
  through the menubar is infinitely more efficient." ([MPU v3](https://talk.macpowerusers.com/t/scansnap-home-v3/41374))
- Installer swap threads with 41 and 59 comments: "Home is rubbish", "I upgraded and it was a disaster!
  So relieved to have the old version back.", "not as fast to work through"
  ([r/ScanSnap 2024](https://www.reddit.com/r/ScanSnap/comments/1flvr8e/scansnap_manager_organizer_software/),
  [r/ScanSnap 2024](https://www.reddit.com/r/ScanSnap/comments/1gmylrc/psa_installation_files_for_all_scansnap_manager/));
  "it's clear the new software is WAY less intuitive and actually harder to use."
  (same thread)
- "when you "upgrade" a software, you actually "downgrade" its functionality"; drag and drop from
  e-mail is gone ([r/ScanSnap 2024](https://www.reddit.com/r/ScanSnap/comments/1b8s7ij/alternatives_to_scansnap_home/))
- "\"upgraded\" to Home over a year and a half ago and immediately regretted it" (iX500, then removed
  it again) and "The new software makes the whole process take seemingly forever with its multiple
  steps" ([r/ScanSnap 2025](https://www.reddit.com/r/ScanSnap/comments/1lobcth/scansnap_home_vs_scansnap_organizer_what_an/))
- Evernote users: "every time they do an update they take away functionality and now I cannot scan
  directly to Evernote" ([Evernote forum 2023](https://discussion.evernote.com/forums/topic/148499-scansnap-home-no-longer-works-with-evernote-as-of-oct272023-do-not-upgrade-software-to-220/));
  "Personally I rather prefer ScanSnap Manager" ([Evernote forum](https://discussion.evernote.com/forums/topic/145179-moved-from-evernote-scansnap-to-scansnap-home/))
- Counter-voice: Evernote forum regulars call Home "really not bad" once the profiles are set up
  ([Evernote forum](https://discussion.evernote.com/forums/topic/146585-scansnap-manager-support-ends-october-2024/)).

**What wins them:** import of existing ScanSnap Home profiles (Lectoscan has a proposal in
`docs/scansnap-home-profiles.md`), fast profile switching from the tray and the panel, per-profile
target folder, and "send by e-mail" / "print" after the scan. Above all the Manager feel: quick, few
steps, no library in the way.

### 9. Updates, OS breakage, firmware, nagging

**Frequency: very common (25+; 12 before).** The browser pass added the biggest jump here: Reddit has
several 2025-2026 threads with 30-50 comments each, many from IT staff.

- PFU FAQs for broken releases: macOS Sequoia, macOS 14.4, Windows 11 24H2, Windows 11 with
  CrowdStrike (slow or broken), macOS 26 needs 3.1.1+ ([PFU troubleshooting](https://scansnap-faq.pfu.ricoh.com/hc/en-us/categories/13329883935769-Troubleshooting)).
- "it is on top of whatever I'm doing and it's really driving me nuts." (update notice,
  [MPU](https://talk.macpowerusers.com/t/scansnap-notification-driving-me-crazy/34471)); "I also dislike the
  nagging notifications." ([mjtsai.com comments](https://mjtsai.com/blog/2024/07/11/ricoh-scansnap-ix1600/))
- Amazon reviewer (via search summary): updates to the scanner "once or twice a week" were annoying.
- "after three updates, they still hadn't fixed it" ([MPU post 66](https://talk.macpowerusers.com/t/does-anyone-use-scansnap-home-software/8582?page=4));
  "the new software had some bugs that took them over a year to fix" ([MPU](https://talk.macpowerusers.com/t/scansnap-ix1600/26884))
- "I had to switch to ExactScan when I "upgraded" to Mojave" ([HN](https://news.ycombinator.com/item?id=34525970))
- "still not Universal for Apple Silicon yet" (2025, [MPU v3](https://talk.macpowerusers.com/t/scansnap-home-v3/41374)).
  Fixed since ScanSnap Home 3.6.0 for Mac on 2026-03-03 ([ifun.de](https://www.ifun.de/scanner-software-scansnap-home-fuer-apple-prozessoren-optimiert-275467/));
  a commenter there still saw parts running under Rosetta.
- Windows update KB5055523 together with CrowdStrike stopped ScanSnap Home in April 2025 for an IT
  team of "several thousand users" with "MANY" iX500/iX1500; 53 comments, mostly admins, the fix was
  to uninstall the KB ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1jz0fzn/scansnap_home_scanner_not_detected_icon_status_is/))
- A combined firmware and software update in March 2026 gave error -6 on iX500, iX1300, iX1400 and
  iX1500 for about two months: "Firmware bricked my scanner", "I AM LIVID ... (many times, they
  self-installed at the most inconvenient times)", "Ricoh broke our Fujitsu scanner. Why would we buy a
  new Ricoh scanner?". Support "didn't know of any way to roll back"; the workaround was running
  `SsClose.bat` each time ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1rsztxm/scansnap_home_broken_after_last_update/))
- macOS 27 (and macOS 15.8, per an ifun.de reader): scans hung at "Image processing" from June to the
  4.1.0 fix in autumn 2026, offices included ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1u6vzaj/scansnap_home/),
  [r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1way1xp/mac_image_processing_stuck/));
  German readers: "Ist jedes Jahr dasselbe." ([ifun.de](https://www.ifun.de/scansnap-home-macht-probleme-unter-macos-27-289028/))
- iX500 cloud scanning needed a firmware update from April 2026; the update download failed behind a
  Pi-hole, and owners with a broken USB port could not update at all ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1sscnqr/ix500_no_more_purple_light_no_longer_able_to_use/)).
- The update flow itself: one reader counted about 14 steps, with the password twice, an add-on
  opt-out, the licence, and a privacy policy that has to be opened in a browser before the box can be
  ticked ([ifun.de](https://www.ifun.de/scanner-software-scansnap-home-fuer-apple-prozessoren-optimiert-275467/));
  "Die andauernden Updates nerven bei dem Gerät." ([ifun.de](https://www.ifun.de/scansnap-cloud-aenderungen-erzwingen-software-update-276645/))

**What wins them:** quiet updates: one notice, never on top, never during a scan, with a changelog,
and the option to turn checking off (matches the updater plan in the roadmap). A user-level install
without admin rights. Never touch scanner firmware without asking, and keep the previous version
downloadable so users can go back. Test against new macOS and Windows betas before release; for
Lectoscan, "it still worked the day the new OS came out" would be news in this crowd.

### 10. Cloud and privacy

**Frequency: common for privacy (13; 8 before), very common for "let me choose my storage" (23; 17 in
the German App Store set alone).**

- "Dazu noch Zwang, eine proprietäre Cloud zu verwenden?" ([App Store DE](https://apps.apple.com/de/app/scansnap-home/id6447339688))
- Documents that "absolutely must not be published"; no always-on cloud ([TidBITS Talk](https://talk.tidbits.com/t/vuescan-not-the-scansnap-replacement-you-re-looking-for/10418))
- "I suppose this means that I can't control which servers it's talking to" ([mjtsai.com](https://mjtsai.com/blog/2024/07/11/ricoh-scansnap-ix1600/))
- Cloud reliability: "40 % of cloud scans fail and block the scanner for minutes" ([App Store DE](https://apps.apple.com/de/app/scansnap-home/id6447339688))
- Cloud scanning gives up quality control: "then you don't have any options for scanning quality."
  ([MPU 2025](https://talk.macpowerusers.com/t/has-anyones-scansnap-wireless-function-just-stopped/40392))
- Fact: "ScanSnap Cloud utilizes Microsoft Azure" ([PFU press](https://www.pfu.ricoh.com/global/scanners/news/press190226.html)),
  and scans pass through PFU servers, where they are kept for two weeks ([EU terms](https://www.pfu.ricoh.com/imaging/scansnap-cloud/eu/term/)).
- Most cloud reviews ask for *their own* cloud (iCloud, OneDrive, pCloud, WebDAV), not for PFU's.
- "Der Scanner kann ohne PC nur in die Cloud scannen, der man dann vertrauen muss. NoGo."
  ([Amazon.de iX1300 review](https://www.amazon.de/gp/customer-reviews/R282MDEY0U4FUF)); "Die Option ohne
  PC zu scannen, wenn man die Dokumente zu Ricoh schickt, auch nicht." ([Amazon.de iX1600 review](https://www.amazon.de/gp/customer-reviews/R1S4WEWK142UDR))
- "I'm not a fan of my documents going through their cloud, but at least it works." (while the local
  path was broken, [r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1u6vzaj/scansnap_home/)); a
  business user turned down a third-party app he thought "only loads to the cloud"
  ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1vylc3a/ix500_no_connection_solved_yet/))
- "Would be nice if you added iCloud" ([App Store US](https://apps.apple.com/us/app/scansnap-home-scan-pdf-ocr/id6447339688?see-all=reviews));
  the iX2500 "does not support customer cloud providers (like, webdav)" ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1lslmmz/ix2500_differences_from_ix1600/))
- What people like about ScanSnap Cloud is the *standalone* part: "after that, no need for my Mac
  anymore" ([Evernote forum](https://discussion.evernote.com/forums/topic/148499-scansnap-home-no-longer-works-with-evernote-as-of-oct272023-do-not-upgrade-software-to-220/)).
  They want the PC-free workflow, not the vendor cloud.

**What wins them:** "nothing leaves your network" as a checkable promise (open source, no telemetry,
local OCR), plus targets the user owns: folder, SMB, WebDAV/Nextcloud, Paperless. Lectoscan's README
already says scans never go to AI or cloud services; put it on the website's first line.

### 11. Reliability: crashes, stuck scans, lost data

**Frequency: common (15; 10 before).**

- "the software crashes and the scan stops midway through" ([MPU post 77](https://talk.macpowerusers.com/t/does-anyone-use-scansnap-home-software/8582?page=4))
- "Migration führt zu DatenVerlust ... viele Dateien fehlen." and "Beim Scan eines langen Kassenbons
  wird nur ein Teil gespeichert" ([App Store DE](https://apps.apple.com/de/app/scansnap-home/id6447339688))
- PFU FAQs: "ScanSnap Home Is Stuck in the [Scanning] Status", blurred PDFs in 2.10.0, records lost
  when files are moved outside the app ([PFU troubleshooting](https://scansnap-faq.pfu.ricoh.com/hc/en-us/categories/13329883935769-Troubleshooting)).
- Third-party clients hit the same edge cases: "a jam ends the scan instead of waiting for the panel"
  ([scansnack #24](https://github.com/elte0/scansnack/issues/24)), "reports a dropped connection as an
  empty hopper, which aborts scans and truncates batches" ([panelbeater #22](https://github.com/appositeit/panelbeater/issues/22)).
- iX2500 (a faulty unit, fixed by an exchange): after each sheet it thought the feeder was jammed, "and
  if I was scanning to a network (samba) location, it will then remove the file"
  ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1lslmmz/ix2500_differences_from_ix1600/))
- OCR fails "ohne ersichtlichen Grund" with no useful error, so "ohne Bildschirm verliert man die
  Kontrolle was erfolgreich gescannt wurde" ([Amazon.de iX1300 review](https://www.amazon.de/gp/customer-reviews/R282MDEY0U4FUF))
- "Half the time after "scan to folder", the document is not even visible in the "recent scans"."
  ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/122sy7g/scansnap_on_linux/))

**What wins them:** never lose a page: keep finished pages on a jam or a network drop (Lectoscan does
this), write files atomically, show double feeds clearly, keep raw pages until the PDF is safely
written, and save a diagnostic log without personal data. When the scanner has no screen to show
an error (headless, panel scans), report failures somewhere the user sees them: the panel, a
notification, a `_FAILED` file next to the output.

### 12. OCR: speed, quality, languages

**Frequency: common (14; 10 before).**

- "slow even for tiny documents on an M1 Mac" ([mjtsai.com](https://mjtsai.com/blog/2024/07/11/ricoh-scansnap-ix1600/));
  "I have never figured out what the scanner itself or just the ScanSnap software actually does for
  OCR." (comments there)
- ABBYY-based OCR "makes for interesting jumbles when you have tables" ([HN](https://news.ycombinator.com/item?id=20740881))
- Mobile app has no OCR: "Kein Dark-Mode + kein OCR = kein State of the Art App." (6 of 46 German
  reviews mention missing OCR, [App Store DE](https://apps.apple.com/de/app/scansnap-home/id6447339688))
- On Linux you "would lose OCR" ([HN](https://news.ycombinator.com/item?id=22167918))
- Languages come as separate OCR packs (Europe, Asia 221 MB) ([PFU help](https://www.pfu.ricoh.com/imaging/downloads/manual/scansnap_help/en/pc/topic/refer_ocrpack.html));
  direct-to-NAS has no OCR at all (FAQ in theme 6).
- Language mismatch also hits names: "File name {name} comes out in German for English documents"
  ([Scan #76](https://github.com/holgerkrupp/Scan/issues/76))
- iX500 owner, 2026: "I find its OCR quality pretty poor" and "ScanSnap Home's OCR doesn't seem to
  reduce file size at all"; the bundled ABBYY FineReader for ScanSnap is Intel-only and dies with
  Rosetta ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1w9encd/abbyy_finereader_for_scansnap_support_ending_on/))
- OCR that fails silently (Amazon.de iX1300 review in theme 11); a Mac user ran tesseract and ocrmypdf
  over ScanSnap Home's temp files while its OCR step hung ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1u6vzaj/scansnap_home/)).

**What wins them:** local OCR that is fast enough not to notice, with a text layer that lines up when
you select text, multiple languages per document, and re-running OCR later. Lectoscan measured 59-146 ms
per A4 page on Windows and ~1 s on Linux with Tesseract. That speed is worth advertising.

### 13. File names and sorting

**Frequency: common (11; 8 before).**

- An iX500 owner is "not happy with the default naming options in the Scansnap software" and wants
  "YYYY-MM-DD - Custom Text" names ([MacRumors](https://forums.macrumors.com/threads/scansnap-scanned-file-naming-options.1821824/), read directly in the browser pass)
- "Yes auto title from ScanSnap is pain... Crypticall... Would be better to turn off."; offices type
  each name by hand ([r/ScanSnap 2026](https://www.reddit.com/r/ScanSnap/comments/1wqvmm1/is_anybody_using_scansnap_home_as_no1_sms/))
- Automatic names don't apply when saving to a network folder (iX2500 review in theme 6).
- Wish: "dass das Dokument halbwegs erkannt wird und bei bestimmten Begriffen vorsortiert und in
  bestimmte Ordner gespeichert wird" ([ifun.de](https://www.ifun.de/scansnap-manager-wird-endgueltig-abgeloest-211807/));
  the Paperless answer in the same thread scares people off: "gefühlte 30 Schritte durchklicken – inkl.
  Terminal"
- Counter-voice: an iX1300 reviewer likes that names use subject and date automatically
  ([Amazon.de review](https://www.amazon.de/gp/customer-reviews/R8RLDCA5ETDDL)).
- "Also don't like the ways it does file naming and management." ([MPU post 71](https://talk.macpowerusers.com/t/does-anyone-use-scansnap-home-software/8582?page=4))
- "das Ändern des automatisch vergebenen Dateinamen [geht] nicht" ([App Store DE](https://apps.apple.com/de/app/scansnap-home/id6447339688));
  "you can't name the files in the app as your scan them if they are going to the cloud" (now also read
  on the [App Store US](https://apps.apple.com/us/app/scansnap-home-scan-pdf-ocr/id6447339688?see-all=reviews) page)
- Users keep pattern rules in other tools (DropIt, Hazel) and fear migrating them
  ([HN](https://news.ycombinator.com/item?id=44929050), [MPU](https://talk.macpowerusers.com/t/does-anyone-use-scansnap-home-software/8582))
- New competitors lead with this: Cendatur proposes a name from the first pages on-device;
  holgerkrupp/Scan names files `{docdate} {type} {subject} {person}`.

**What wins them:** name from content (document date, sender, subject) with a fallback pattern, an
editable name field right after the scan, and simple rules ("if text contains X, put in folder Y").

### 14. Receipts and business cards

**Frequency: recurring (7; 6 before).**

- After the switch to ScanSnap Home: "I lost all of my scanned in annotated business cards - a serious
  loss for me." ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1b8s7ij/alternatives_to_scansnap_home/))
- CardMinder is gone, and installing ScanSnap Home uninstalls it ([PFU FAQ](https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/38341306681625-Can-I-download-CardMinder));
  users look for replacements ([MPU](https://talk.macpowerusers.com/t/good-replacement-for-scansnaps-included-cardminder-software/10514)).
- Long receipts get cut off: App Store DE (above); "a receipt longer than that gets cut off"
  ([snaphatch #17](https://github.com/allardvdb/snaphatch/issues/17)); receipts "arrive at full feeder
  width" ([ix500-netscan #1](https://github.com/dasmaddin/ix500-netscan/issues/1)).
- Loved old flow: "scan a bunch of small receipts in their carrier and then Scan to Print"
  ([MPU post 62](https://talk.macpowerusers.com/t/does-anyone-use-scansnap-home-software/8582?page=4)).

**What wins them:** automatic paper length for long receipts, crop to the slip, a receipt profile
with date/vendor/amount to CSV, and business cards to vCard. Lectoscan's crop and the TODO items for
receipts and cards match.

### 15. Image quality and file size (the bar a replacement must meet)

**Frequency: recurring (7; 6 before).** This comes from people who *tried* to leave ScanSnap
software. One iX500 owner wants the opposite: smaller PDFs than ScanSnap Home makes, as ABBYY used to
deliver (theme 12).

- "PDF file size is 5 times bigger than the same document scanned with ScanSnap" (MRC with JBIG2/JPX,
  [NAPS2 #1000](https://github.com/cyanfish/naps2/issues/1000)); "Auto detect Color/Gray/BW ... per page"
  ([NAPS2 #999](https://github.com/cyanfish/naps2/issues/999))
- DIY results "worse than scanpdf" for cropping; too eager to go black-and-white
  ([HN](https://news.ycombinator.com/item?id=37808986))
- MelonBerry users: "Multiple pages takes longer than OEM" ([MelonBerry #1](https://github.com/joshkerr/melonberry/issues/1))

**What wins them:** small PDFs (auto colour/grey/BW per page, later MRC), crop and deskew that are
as good as ScanSnap's, and no slowdown versus the vendor app. Both auto colour and MRC are on
Lectoscan's TODO.

### 16. Price and UX of the alternatives

**Frequency: common (12; 5 before), and it decides switching.**

- VueScan (USB, many brands) is now sold as a one-time licence or a subscription. The UK page on
  2026-12-13 showed Standard £67.45 one-time or £22.46/yr, Professional £134.95 one-time or £44.96/yr
  (sale prices; list £74.95/£29.95 and £149.95/£59.95) ([hamrick.com](https://www.hamrick.com/purchase-vuescan.html)).
  A VueScan reviewer (2026) bought it to "get rid of the incomprehensible and bloated ScanSnap
  software" ([Trustpilot](https://www.trustpilot.com/review/hamrick.com?page=7)), which shows people pay to escape.
- VueScan UX: "the frustrations with the UI and UX are real", "difficult to configure and use";
  and nobody expected Wi-Fi scanning from it ([TidBITS Talk](https://talk.tidbits.com/t/vuescan-not-the-scansnap-replacement-you-re-looking-for/10418)).
- "Für USB-Betrieb unter Linux gibt es VueScan als kostenpflichtigen Workaround." ([darkwolfcave.de](https://darkwolfcave.de/dokumentenscanner-paperless-ngx-vergleich/))
- ExactScan Pro is recommended as the Mac replacement ("Light years better", [MPU](https://talk.macpowerusers.com/t/scansnap-notification-driving-me-crazy/34471)), but it's paid and USB.
- The Wi-Fi gap, in German: "Leider unterstützt weder VueScan noch ExactScan das scannen over WiFi am
  Mac und iPhone! Eines der besten Funktionen meines ScanSnap ix100." ([ifun.de](https://www.ifun.de/scansnap-manager-wird-endgueltig-abgeloest-211807/))
- NAPS2 is the default tip on r/linux, r/macapps and ifun.de, but an iX500 owner who tried NAPS2 and
  VueScan "irgendwie ... nicht einrichten" could ([ifun.de](https://www.ifun.de/scansnap-home-macht-probleme-unter-macos-27-289028/)).
- Some leave the brand: "This is the reason I switched over to Epson scanners."
  ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1lobcth/scansnap_home_vs_scansnap_organizer_what_an/)),
  Brother ([ifun.de](https://www.ifun.de/scansnap-manager-wird-endgueltig-abgeloest-211807/)), Epson
  ES-500W/ES-580W for headless Paperless (theme 7).
- New software rivals in 2026: scansnack (open-source Wi-Fi client, see theme 2) and ShabuBox, a Mac app
  with local AI filing that drives ScanSnaps; its beta call drew 42 comments, mostly "I have a ScanSnap,
  let me test" ([r/macapps](https://www.reddit.com/r/macapps/comments/1qeux1c/100_local_native_document_management_app_shabubox/)).
  Its developer now answers ScanSnap support threads with a link to his app.
- Not everyone wants a third-party app: "I'm not interested in 3rd party applications at this time."
  (an office with several Macs, [r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1way1xp/mac_image_processing_stuck/))

**What wins them:** free, open source, and **Wi-Fi with the touch-panel button**, which no paid
alternative offers for these models. Against the new free rivals: breadth (Windows, Linux, headless,
more models) and finished output (OCR, names, targets), not just "it can scan".

### Smaller themes

- **Multi-user / several PCs:** the panel's user list decides who gets the scan; people want PC and
  Mac on one scanner (MPU threads above). Common (11; 8 before). Newer posts are about offices:
  a shared VM over Remote Desktop, two users on one PC, a scanner stuck on an old PC (theme 5).
- **One app for a mixed fleet:** offices with S1500s and a new iX2500 can't run ScanSnap Manager and
  ScanSnap Home side by side ([r/ScanSnap](https://www.reddit.com/r/ScanSnap/comments/1lslmmz/ix2500_differences_from_ix1600/)).
  Occasional (3), but a clear opening.
- **On-device preview / panel UX:** "I also wish that it could preview the scan on the device's own
  display"; a pause of "a few seconds" before the next document ([mjtsai.com](https://mjtsai.com/blog/2024/07/11/ricoh-scansnap-ix1600/)).
- **TWAIN missing** for scanning into other apps (same page; also [paperless-ngx #5042](https://github.com/paperless-ngx/paperless-ngx/discussions/5042):
  "lack of twain drivers"). An eSCL/AirScan bridge (as scansnack and AirScap do) would answer this.
- **Mobile app:** iPad portrait-only was the top complaint in 2023-2024 (4 German, 2 Canadian
  reviews). Out of scope for Lectoscan, but it shows how basic the vendor's priorities feel to users.
- **Straight-through feeder** (iX1300) not selectable in NAPS2 ([#707](https://github.com/cyanfish/naps2/issues/707)):
  model-specific paper paths matter.

---

## What users wish for (top 10)

After the browser pass; the old position is in brackets.

1. (1) Keep my scanner working: support for the iX500, iX1500, iX1300 and iX100 over Wi-Fi, old and
   new models in one app, no forced hardware upgrade.
2. (4) Wi-Fi that reconnects by itself without power-cycling the scanner, plus manual IP entry and
   clear error messages.
3. (2) A Linux app, and a headless service for a Pi or NAS, where the scan button just works.
4. (3) Scan straight to my NAS / SMB / WebDAV / Paperless, with OCR, naming, one PDF per sheet and
   blank pages removed, without a PC running.
5. (new) Updates that never break a working setup: no surprise installs, no forced firmware, a way
   back to the last good version.
6. (6) A small app like the old ScanSnap Manager: sits in the tray, asks where to save, saves plain
   files, no library that owns my files.
7. (5) No account, no cloud, no telemetry; my storage, my files.
8. (7) Searchable PDFs with fast local OCR in my languages, and a clear message when OCR fails.
9. (8) Smart file names (date from the document, sender, subject) and a target folder per profile,
   also when saving to the network.
10. (9 + 10) Small, clean PDFs (auto colour/grey/BW, crop/deskew, long receipts kept whole), fast
    profile switching, profile import from ScanSnap Home, e-mail/print after scan.

## Ranked: what would make users switch to Lectoscan

Ranked by how often the pain comes up, multiplied by how directly Lectoscan can answer it.

1. **"Your old ScanSnap works again, over Wi-Fi, with the button."** Supporting the iX500 and iX1500
   (then iX1300/iX100) is the single biggest pull. Those owners are angry, numerous and have no vendor
   option. Many already wrote one-model hobby tools, which shows the demand and the gap. (Themes 1, 2)
2. **"Linux, first class: desktop app and headless service."** A `.deb`/`.rpm`/AppImage app exists;
   add a documented systemd/container mode for an always-on box that delivers finished PDFs.
   Nobody owns this niche yet; scansnack is the one to watch (macOS first, few models so far).
   (Themes 2, 6)
3. **"It just keeps working."** (was 5) Self-healing Wi-Fi after sleep, standby and router restarts,
   honest diagnostics when it can't connect, and updates that never break a working setup: no
   firmware pushes, the last version stays downloadable, tested on new OS betas. Reddit made this
   much bigger than it looked: Wi-Fi resets and update breakage are the most common 2025-2026
   threads. (Themes 3, 9)
4. **"Scan button to Paperless/NAS, finished PDF, no PC needed."** (was 3) Searchable, rotated,
   deskewed, named PDFs to SMB, WebDAV or Paperless (API or consume folder, written atomically), with
   one PDF per sheet, blank pages removed and double-feed detection. This beats the iX1600/iX2500
   direct-to-share mode, which drops OCR, names and splitting. The competitor here is an Epson
   ES-580W, so the pitch is "your ScanSnap can do this too". (Themes 6, 7)
5. **"No account, no cloud, open source, small, like the old ScanSnap Manager."** (was 4) Say it up
   front and keep it true: local OCR, plain files, 4 MiB installer, no admin rights, quiet updates,
   tray icon, one question (where to save). This answers the bloat, licence, privacy, nag and
   Manager-nostalgia complaints in one sentence. (Themes 4, 5, 8, 9, 10)
6. **Never lose a page.** Pages kept on jams and network drops, atomic writes, double-feed warnings,
   failures reported even without a screen. (Theme 11)
7. **Smart output:** content-based file names, per-profile folders, receipts to CSV, business cards to
   vCard, small PDFs (auto colour, later MRC). (Themes 13, 14, 15)
8. **Easy move from ScanSnap Home:** profile import, a "quit ScanSnap Home" button (exists), runs next
   to ScanSnap Home or Manager for mixed fleets, and multi-PC use explained as a feature. (Themes 5, 8)

Notes for positioning: be careful with "the best". Professional reviewers rate ScanSnap Home's
capture-and-organise features highly, and some users are happy with it. The pitch that matches the
evidence is *control and longevity*: your scanner, your network, your files, on every OS, for as long
as the hardware lasts. Retail reviews (Amazon.de, Best Buy) love the hardware; nobody there asks for a
better scanner. The opening is the software around it, and it gets bigger every time an update breaks
something.

## Sources added with a browser (2026-12-13)

Read with a Playwright browser like a person would: no sign-in, no captcha, a pause between pages,
about 60 pages in total. Only what the page shows without an account.

| Site | Result | New sources used |
| --- | --- | --- |
| Reddit (www.reddit.com) | Worked. old.reddit.com redirects to the login page. Subreddit search returns only the first few results per query, so several queries per subreddit. | 26 threads: 22 in r/ScanSnap, 2 in r/Paperlessngx, 1 each in r/linux and r/macapps (r/homelab only had a crosspost). r/selfhosted and r/DataHoarder threads found had no ScanSnap software content. r/paperless is about paper-free offices in general. |
| Amazon.de | Product pages worked; the full review list with the 1-3 star filter needs sign-in. About 13 "top" reviews visible per product, mostly 4-5 stars. | 5 product pages (iX1600, iX2500, iX1300, iX1500, iX500), 8 reviews quoted (two 1-star, one 4-star with complaints, five positive) |
| amazon.com | Blocked: error page on search, bot page ("continue shopping") on the product page. Not clicked through. | 0 |
| Best Buy (US) | Worked after the country picker. Few reviews: iX1600 1 (syndicated), iX1500 7, iX500 164 (4.9 of 5, none below 3 stars). iX1300 and iX2500 not listed. | 3 product pages, used as counter-evidence only |
| Newegg | Blocked by a Cloudflare bot check. | 0 |
| MacRumors forums | Search blocked by Cloudflare; single thread pages open. A web search found no other relevant threads. | 1 thread (the file-naming one, now verified) |
| Evernote forum | Worked. | 4 threads |
| ifun.de | Worked, including reader comments. | 4 articles with 6-28 comments each |
| App Store US | Worked: 4.8 of 5 from 1.7K ratings, about 10 reviews shown. | 1 page, 6 critical reviews used |
| App Store UK | Worked: 71 ratings, only 2 reviews shown, both positive. | 1 page, nothing to quote |

What the browser pass changed: Reddit made "updates that break a working setup" and the Manager-to-Home
loss much bigger, and confirmed Wi-Fi and old models as the top two. It showed that headless Paperless
users mostly solve their problem with other hardware (Epson, Brother), and that two free rivals
(scansnack, ShabuBox) started in 2026. Retail pages added little anger but useful details about the
direct-to-share limits and one-PC offices.
