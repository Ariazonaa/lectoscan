// The README and website screenshots as on Windows (docs/screenshots: main, main-glass, editor,
// settings, profile-editor, import, quick-scanning, quick), without the app: for when Windows
// Sandbox does not start (else ../screenshots/shoot-sandbox.ps1 takes them from the real app). The
// windows' pages (apps/lectoscan/ui, the same the app shows) load in headless Chromium, the engine
// of WebView2, with a made-up app interface that carries out the same steps files as the sandbox
// (../screenshots/steps-*.json) with the same settings (../screenshots/settings-*.json), the same
// made-up ScanSnap Home profiles and the same made-up scans, prepared as the app prepares them.
//
// Pages, 150 dpi, prepared by the app's code:
//   cargo run -p lectoscan-cli --example test-pages -- scans <raw>
//   cargo run -p lectoscan-doc --example page -- --crop --clean --dpi 150 --out <pages> \
//     <raw>/p01.jpg <raw>/p02.jpg <raw>/p03.jpg <raw>/p04.jpg <raw>/p05.jpg
// In the Playwright container (from the repository root), with the PC's Segoe UI files
// (C:\Windows\Fonts\segoeui*.ttf, seguisb.ttf, SegUIVar.ttf) in <fonts>; they stay out of the
// repository:
//   docker run --rm -v "$PWD:/src" -v <pages>:/pages -v <fonts>:/usr/share/fonts/segoe:ro \
//     -v <out>:/out -w /src/tools/app-test/mock mcr.microsoft.com/playwright:v1.66.1-noble sh -c \
//     'npm i --no-save --no-audit --no-fund playwright@1.66.1 >/dev/null && node windows-shots.mjs /pages /out'
// Exit code 1 when a step or a check fails.

import { readFileSync, mkdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { chromium } from 'playwright';

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, '../../..');
const ui = join(repo, 'apps/lectoscan/ui');
const shotsDir = join(repo, 'tools/app-test/screenshots');
const [pagesDir, out] = process.argv.slice(2);
if (!pagesDir || !out) {
  console.error('usage: node windows-shots.mjs <pages> <out>');
  process.exit(2);
}
mkdirSync(out, { recursive: true });
const json = (path) => JSON.parse(readFileSync(path, 'utf8'));

let failed = 0;
function check(ok, what) {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failed++;
}

// ---------- the made-up settings and scans ----------

function settingsFor(lang) {
  const full = json(join(here, 'settings.json'));
  const shot = json(join(shotsDir, `settings-${lang}.json`));
  const automatic = full.profiles.find((p) => p.automatic);
  const profiles = [
    ...shot.profiles.map((p) => ({ ...full.profiles[0], targets: [{ kind: 'folder', path: p.folder }], ...p })),
    { ...automatic, name: lang === 'de' ? 'Automatisch' : 'Automatic', folder: 'D:\\Scans', targets: [{ kind: 'folder', path: 'D:\\Scans' }] },
  ];
  return { ...full, ...shot, profiles, appearance: 'black' };
}

// width and height of a JPEG (its frame header)
function jpegSize(b) {
  for (let i = 2; i < b.length;) {
    if (b[i + 1] >= 0xc0 && b[i + 1] <= 0xc2) return { height: b.readUInt16BE(i + 5), width: b.readUInt16BE(i + 7) };
    i += 2 + b.readUInt16BE(i + 2);
  }
  throw new Error('no JPEG');
}
// the invoice (two sheets, blank backs) and the receipt (its profile scans in grey)
const FILES = { 1: 'p01.jpg', 2: 'p02.jpg', 3: 'p03.jpg', 4: 'p04.jpg', 5: 'p05-gray.jpg' };
const page = (id, sheet, side, blank) => ({ id, sheet, side, ...jpegSize(readFileSync(join(pagesDir, FILES[id]))), rotate: 0, blank });
const INVOICE = [page(1, 1, 'front', false), page(2, 1, 'back', true), page(3, 2, 'front', false), page(4, 2, 'back', true)];
const RECEIPT = [page(5, 1, 'front', false)];
// what the app reads from the letter, as printed on it
const READ = (lang) => ({ date: '2026-12-08', type: lang === 'de' ? 'Rechnung' : 'Invoice', sender: 'Musterwerke GmbH', subject: 'Rechnung Nr. RE-2026-0417' });

// ../screenshots/PfuSsHome.xml as the app reads it (crates/lectoscan-app/src/scansnap_profiles.rs)
function imported(t) {
  const tag = (x, name) => (x.match(new RegExp(`<${name}\\b[^>]*>([^<]*)<`)) || [])[1];
  const xml = readFileSync(join(shotsDir, 'PfuSsHome.xml'), 'utf8');
  const found = [...xml.matchAll(/<Profile>\s*<ProfileID>[\s\S]*?<\/Profile>/g)].map(([x]) => ({
    id: tag(x, 'ProfileID'),
    profile: {
      name: tag(x, 'ProfileName'), folder: tag(x, 'Folder'), dpi: Number(tag(x, 'Reso')), color: 'color',
      duplex: tag(x, 'ScanBtnSet') === '0', format: tag(x, 'Format') === '1' ? 'jpeg' : 'pdf', ocr: tag(x, 'Searchable') === '1',
    },
    notes: [
      tag(x, 'DocType') === '3' ? t['import.note.receipt'] : null,
      tag(x, 'TypFN') === '0' ? t['import.note.automatic_file_name'] : null,
      tag(x, 'TypFN') === '1' ? t['import.note.file_name_approximate'] : null,
    ].filter(Boolean),
  }));
  // in the scanner's order
  const order = [...xml.split('<Devices>')[1].matchAll(/<Profile>(\w{32})\d<\/Profile>/g)].map((m) => m[1]);
  return order.map((id) => found.find((f) => f.id === id)).map(({ profile, notes }) => ({ profile, notes }));
}

// ---------- the made-up app interface ----------

// Runs in the page before its scripts: `d` holds the answers, the scans and the scanner's state.
function mockInterface(d) {
  const handlers = {};
  const emit = (name, payload) => (handlers[name] || []).forEach((f) => f({ payload }));
  const s = d.settings;
  const active = () => s.profiles.find((p) => p.id === s.profile);
  const status = () => ({
    state: 'connected', text: d.strings['status.ready'], scanning: d.scanning, progress: null, scansnap_home: false, saving: false,
    device: { model: 'ScanSnap iX1600', firmware: '0T00', pages_total: d.counter, roller_sheets: 200000, roller_due: false },
  });
  const review = () => {
    const read = active().id === 'pdocs' ? d.read : null;
    const fields = read ? Object.keys(read).map((key) => ({
      key, label: d.strings['review.field.' + key], value: read[key], read: read[key], edited: false,
    })) : [];
    return { fields, name: read ? `${read.date} ${read.sender}` : '', edited: false, language: '' };
  };
  const commands = {
    i18n: () => ({ lang: s.language, strings: d.strings, platform: 'windows' }),
    settings_get: () => s,
    profile_select: ({ id }) => { s.profile = id; return s; },
    status,
    test_connection: status,
    pair: () => ({ profile_written: true }),
    has_identity: () => true,
    suggested_name: () => `${d.read.date} ${d.read.sender}`,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [], start_scan: false, show_recent: false }),
    part_sizes: () => [],
    auto_docs: () => [],
    page_marks: () => [],
    target_choices: () => [],
    review_get: review,
    review_set: review,
    hotkey_status: () => ({ state: 'off', keys: s.scan_hotkey_keys }),
    scanner_ip: () => '192.0.2.41',
    appearances: () => ['black', 'glass'].map((id) => ({ id, name: d.strings['settings.appearance.' + id] })),
    ocr_languages: () => ({ system: 'windows', installed: [{ tag: 'de-DE', name: 'Deutsch' }], missing: [] }),
    automation_get: () => ({ api: '', api_port: 8765, mqtt: false, mqtt_url: '', mqtt_user: '', token: false, connected: false }),
    import_read: () => d.imported,
    // the sheets count at the scanner, both fed sheets of the invoice included
    scan: () => { d.counter += 2; emit('pages-added', { pages: d.invoice, error: null, profile: s.profile }); },
    dev_fake: ({ action, n }) => { if (action === 'counters') d.counter = n; },
    quick_get: () => (d.scanning ? null : d.quick),
  };
  window.__mock = {
    fits: [],
    // the button scan's pages are there
    scanned: () => { d.scanning = false; emit('quick-update', null); },
  };
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        if (cmd === 'quick_fit') window.__mock.fits.push(args.height);
        const a = commands[cmd] ? commands[cmd](args || {}) : null;
        return a === undefined ? null : JSON.parse(JSON.stringify(a));
      },
    },
    event: {
      listen: async (name, f) => {
        (handlers[name] = handlers[name] || []).push(f);
        return () => {};
      },
    },
  };
}

// ---------- run ----------

async function open(context, file, size, data, errors) {
  const p = await context.newPage();
  await p.setViewportSize(size);
  p.on('pageerror', (e) => errors.push(`${file}: ${e}`));
  await p.addInitScript("window.LECTOSCAN_APPEARANCE = 'black';");
  await p.addInitScript(mockInterface, data);
  await p.goto(pathToFileURL(join(ui, file)).href);
  await p.waitForFunction(() => document.readyState === 'complete');
  return p;
}

async function run(browser, lang) {
  const strings = json(join(repo, `crates/lectoscan-app/locales/${lang}.json`));
  const settings = settingsFor(lang);
  const receipts = settings.profiles.find((p) => p.id === 'preceipts');
  const tax = settings.favorite_folders[0];
  const data = {
    strings, settings, counter: 48210, scanning: false, read: READ(lang), invoice: INVOICE, imported: imported(strings),
    quick: {
      result: { pages: RECEIPT, error: null, profile: 'preceipts' },
      name: `2026-12-20 ${lang === 'de' ? 'Beleg' : 'Receipt'} 1`,
      targets: receipts.name, profile: receipts.name, format: 'pdf',
      ocr: true, drop_blank: true, ask: true, parts: [1], note: null, automatic: false, docs: [], profiles: [],
      offer: [
        { target: { kind: 'folder', path: receipts.folder }, name: receipts.name, path: receipts.folder, on: true, own: true },
        { target: { kind: 'folder', path: tax }, name: tax.split('\\').pop(), path: tax, on: false, own: false },
      ],
      choices: [], saved: null, collecting: false, direct: false, timeout_secs: 0,
    },
  };
  const context = await browser.newContext({
    deviceScaleFactor: 1, colorScheme: 'dark', locale: lang === 'de' ? 'de-DE' : 'en-US',
    userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko)',
  });
  await context.route('http://page.localhost/**', (r) => r.fulfill({
    contentType: 'image/jpeg', headers: { 'access-control-allow-origin': '*' },
    body: readFileSync(join(pagesDir, FILES[new URL(r.request().url()).pathname.slice(1)])),
  }));
  const errors = [];
  const main = await open(context, 'index.html', { width: 1280, height: 840 }, data, errors);
  await main.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  let p = main;
  for (const s of json(join(shotsDir, `steps-${lang}.json`))) {
    if (s.page && s.page.includes('quick')) {
      p = await open(context, 'quick.html', { width: 460, height: 540 }, { ...data, scanning: true, settings: { ...settings, profile: 'preceipts' } }, errors);
    } else if (s.eval) {
      const r = await p.evaluate(s.eval);
      if (/connect|conn/.test(s.eval)) check(r === 'connected', `${lang} ${s.eval}: ${r}`);
    } else if (s.click) {
      await p.evaluate((sel) => document.querySelector(sel).click(), s.click);
    } else if (s.wait) {
      await p.waitForTimeout(s.wait);
    } else if (s.until) {
      const ok = await p.waitForFunction(s.until, null, { timeout: Math.min(s.timeout || 15000, 15000) }).then(() => true, () => false);
      check(ok, `${lang} until ${s.until}`);
    } else if (s.shot) {
      if (s.shot.startsWith('quick-') && !s.shot.startsWith('quick-scanning')) {
        // as tall as the page asks for, as the app makes the window
        const height = Math.max(540, await p.evaluate(() => window.__mock.fits.at(-1) || 0));
        await p.setViewportSize({ width: 460, height });
        await p.waitForTimeout(300);
      }
      await p.mouse.move(0, 0);
      await p.screenshot({ path: join(out, s.shot) });
      const { width, height } = p.viewportSize();
      console.log(`shot ${s.shot}: ${width} x ${height}`);
      if (s.shot.startsWith('quick-scanning')) await p.evaluate(() => window.__mock.scanned());
    }
  }
  const cdp = await context.newCDPSession(p);
  await cdp.send('DOM.enable');
  await cdp.send('CSS.enable');
  const { root } = await cdp.send('DOM.getDocument');
  const { nodeId } = await cdp.send('DOM.querySelector', { nodeId: root.nodeId, selector: '#save' });
  const { fonts } = await cdp.send('CSS.getPlatformFontsForNode', { nodeId });
  check(fonts.every((f) => f.familyName.startsWith('Segoe UI')), `${lang} drawn with ${fonts.map((f) => f.familyName)}`);
  check(errors.length === 0, `${lang}: no script errors ${errors.join('; ')}`);
  await context.close();
}

const browser = await chromium.launch({ args: ['--disable-lcd-text'] });
for (const lang of ['en', 'de']) await run(browser, lang);
await browser.close();
console.log(failed ? `${failed} check(s) failed` : 'all checks passed');
process.exit(failed ? 1 : 0);
