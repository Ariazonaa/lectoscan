// The README and website screenshots as on a Mac (docs/screenshots/mac-*.png), made without a
// Mac: the windows' pages (apps/lectoscan/ui, the same the macOS app shows) load in headless
// Chromium with a made-up app interface that answers as the macOS build does (the texts with
// their `.mac` variants, `platform: 'mac'`, macOS text recognition, a Mac user agent and Mac
// folders), the scrollbars hidden as macOS overlay scrollbars are at rest. Each window is
// photographed at 1x as it is drawn, then put unchanged into a drawn macOS window frame (dark
// title bar, traffic lights, title, rounded corners, shadow) on a transparent background. Text is
// smoothed in grey, as macOS does (no coloured subpixel edges).
//
// The app's font list names only Segoe UI, so WebKit on a Mac falls back to its sans-serif,
// Helvetica; here Nimbus Sans (a free Helvetica clone, fonts-urw-base35) stands in for it, and
// Inter for the system font of the title bar. Both come from the container's package sources.
//
// Pages: the made-up scans of the other screenshots (tools/app-test/README.md), cut as the app
// cuts them:
//   cargo run -p lectoscan-cli --example test-pages -- scans <pages>
//   cargo run -p lectoscan-doc --example crop -- <pages>/p01.jpg <pages>/p02.jpg <pages>/p03.jpg <pages>/p05.jpg
// In the Playwright container (from the repository root, <pages> mounted as /pages):
//   docker run --rm -v "$PWD:/src" -v <pages>:/pages -w /src/tools/app-test/mock \
//     mcr.microsoft.com/playwright:v1.66.1-noble sh -c 'apt-get update -qq && apt-get install -y -qq \
//     --no-install-recommends fonts-urw-base35 fonts-inter optipng >/dev/null && \
//     npm i --no-save --no-audit --no-fund playwright@1.66.1 >/dev/null && \
//     node mac-shots.mjs /pages /tmp/out && optipng -quiet -o5 -strip all /tmp/out/mac-*.png && cp /tmp/out/mac-*.png /src/docs/screenshots/'
// Writes mac-main-*, mac-quick-* and mac-settings-* (de, en) into the output folder, and the bare
// window contents as raw-*.png beside them. Exit code 1 when a check fails.

import { readFileSync, writeFileSync, mkdirSync, mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { chromium } from 'playwright';

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, '../../..');
const ui = join(repo, 'apps/lectoscan/ui');
const [pagesDir, out] = process.argv.slice(2);
if (!pagesDir || !out) {
  console.error('usage: node mac-shots.mjs <pages> <out>');
  process.exit(2);
}
mkdirSync(out, { recursive: true });

let failed = 0;
function check(ok, what) {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failed++;
}

// ---------- texts as the macOS build hands them over ----------

const table = (lang) => JSON.parse(readFileSync(join(repo, `crates/lectoscan-app/locales/${lang}.json`), 'utf8'));
const VARIANTS = ['mac', 'linux'];
const isVariant = (k) => VARIANTS.some((v) => k.endsWith(`.${v}`));

// As lectoscan_app::i18n::strings_on(lang, Some("mac")): the language, then English, then
// German; in each the `.mac` variant first; the variants themselves left out.
function macStrings(lang) {
  const tables = [table(lang), table('en'), table('de')];
  const keys = [...new Set(tables.flatMap((t) => Object.keys(t)))].filter((k) => !isVariant(k)).sort();
  const strings = {};
  for (const k of keys) {
    for (const t of tables) {
      const v = t[`${k}.mac`] ?? t[k];
      if (typeof v === 'string') { strings[k] = v; break; }
    }
  }
  return strings;
}

// ---------- the made-up settings, with Mac folders ----------

const HOME = '/Users/erika';
const macPath = (p) => (typeof p === 'string' && /^[A-Z]:\\/.test(p) ? `${HOME}/${p.slice(3).replace(/\\/g, '/')}` : p);

function settingsFor(lang) {
  const full = JSON.parse(readFileSync(join(here, 'settings.json'), 'utf8'));
  const shot = JSON.parse(readFileSync(join(repo, `tools/app-test/screenshots/settings-${lang}.json`), 'utf8'));
  const template = full.profiles[0];
  const automatic = full.profiles.find((p) => p.automatic);
  const profiles = [
    ...shot.profiles.map((p) => ({ ...template, targets: [{ kind: 'folder', path: p.folder }], ...p })),
    { ...automatic, name: lang === 'de' ? 'Automatisch' : 'Automatic', folder: 'D:\\Scans', targets: [{ kind: 'folder', path: 'D:\\Scans' }] },
  ].map((p) => ({ ...p, folder: macPath(p.folder), targets: (p.targets || []).map((x) => ({ ...x, path: macPath(x.path) })) }));
  return {
    ...full,
    ...shot,
    folder: macPath(shot.folder),
    recent_folders: shot.recent_folders.map(macPath),
    favorite_folders: shot.favorite_folders.map(macPath),
    profiles,
    profile: 'pdocs',
    language: lang,
    scan_hotkey: true,
    scan_hotkey_keys: 'Ctrl+Alt+S',
    autostart: true,
  };
}

// ---------- the made-up app interface ----------

// As in layout.mjs: answers per command, a value or the body of a function of the arguments.
// The macOS build serves pages from page://localhost/, which Chromium cannot load here: the
// pictures are asked for at http://page.localhost/ instead (the app's pages stay as they are).
function mockInterface(answers) {
  const handlers = {};
  window.__mock = {
    calls: [],
    emit: (name, payload) => (handlers[name] || []).forEach((f) => f({ payload })),
  };
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        window.__mock.calls.push([cmd, JSON.parse(JSON.stringify(args || {}))]);
        const a = answers[cmd];
        if (a && a.__fn) return new Function('args', a.__fn)(args || {});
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
  const src = Object.getOwnPropertyDescriptor(HTMLImageElement.prototype, 'src');
  Object.defineProperty(HTMLImageElement.prototype, 'src', {
    ...src,
    set(v) { src.set.call(this, String(v).replace(/^page:\/\/localhost\//, 'http://page.localhost/')); },
  });
}

const MAC_UA = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)';

// The scans: the invoice (two sheets, blank backs) and the receipt, cut by the app's crop.
const FILES = { 1: 'p01-crop.jpg', 2: 'p02-crop.jpg', 3: 'p03-crop.jpg', 4: 'p02-crop.jpg', 5: 'p05-crop.jpg' };
const INVOICE = [
  { id: 1, sheet: 1, side: 'front', width: 1272, height: 1785, rotate: 0, blank: false },
  { id: 2, sheet: 1, side: 'back', width: 1248, height: 1870, rotate: 0, blank: true },
  { id: 3, sheet: 2, side: 'front', width: 1298, height: 1785, rotate: 0, blank: false },
  { id: 4, sheet: 2, side: 'back', width: 1248, height: 1870, rotate: 0, blank: true },
];
const RECEIPT = [{ id: 5, sheet: 1, side: 'front', width: 503, height: 1083, rotate: 0, blank: false }];

// What the app reads from the letter (made up, as printed on it).
function review(lang, read) {
  return { __fn: `
    const read = ${JSON.stringify(read)};
    const t = I18N.strings;
    const fields = read ? ['date', 'type', 'sender', 'subject'].map((key) => ({
      key, label: t['review.field.' + key], value: read[key], read: read[key], edited: false,
    })) : [];
    return { fields, name: read ? read.date + ' ' + read.sender : '', edited: false, language: '' };` };
}
const LETTER = {
  de: { date: '2026-12-08', sender: 'Musterwerke GmbH', type: 'Rechnung', subject: 'Rechnung Nr. RE-2026-0417' },
  en: { date: '2026-12-08', sender: 'Musterwerke GmbH', type: 'Invoice', subject: 'Rechnung Nr. RE-2026-0417' },
};

async function open(browser, page, lang, answers, size) {
  const t = macStrings(lang);
  const context = await browser.newContext({ viewport: size, deviceScaleFactor: 1, userAgent: MAC_UA, locale: lang === 'de' ? 'de-DE' : 'en-US' });
  await context.route('http://page.localhost/**', (r) => {
    const id = new URL(r.request().url()).pathname.split('/').pop();
    return r.fulfill({ contentType: 'image/jpeg', body: readFileSync(join(pagesDir, FILES[id] || FILES[2])) });
  });
  const p = await context.newPage();
  // the generic sans-serif as on a Mac (see the top): Helvetica, here its clone
  const cdp = await context.newCDPSession(p);
  await cdp.send('Page.enable');
  await cdp.send('Page.setFontFamilies', { fontFamilies: { sansSerif: 'Nimbus Sans' } });
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  await p.addInitScript(mockInterface, {
    i18n: { lang, strings: t, platform: 'mac' },
    status: { state: 'connected', text: t['status.ready'], scanning: false, progress: null, scansnap_home: false, saving: false, device: DEVICE },
    test_connection: { state: 'connected', text: t['status.ready'], scanning: false, progress: null, scansnap_home: false, saving: false, device: DEVICE },
    ocr_languages: { system: 'macos', installed: [{ tag: 'de-DE', name: 'Deutsch' }, { tag: 'en-US', name: 'English' }], missing: [] },
    page_marks: [],
    ...answers,
  });
  await p.goto(pathToFileURL(join(ui, page)).href);
  // Nimbus Sans joins "Nr." into "№", which Helvetica does not: no ligatures from the stand-in
  await p.addStyleTag({ content: 'html, html * { font-variant-ligatures: none !important; }' });
  return { p, t, errors, context };
}

const DEVICE = { model: 'ScanSnap iX1600', firmware: '0T00', pages_total: 48212, roller_sheets: 200000, roller_due: false };

// Every word of the window as shown: no Windows wording may be left.
const WINDOWS_WORDS = /Windows|Explorer|Taskleiste|taskbar|notification area|Infobereich|\bPC\b|Strg|Ctrl|[A-Z]:\\/;
async function macWording(p, lang, what) {
  const text = await p.evaluate(() => {
    const seen = [];
    const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    while (walk.nextNode()) {
      const el = walk.currentNode.parentElement;
      if (el && el.offsetParent !== null && getComputedStyle(el).visibility !== 'hidden') seen.push(walk.currentNode.textContent);
    }
    for (const i of document.querySelectorAll('input, select')) if (i.offsetParent !== null) seen.push(i.value || '', i.selectedOptions ? [...i.selectedOptions].map((o) => o.text).join() : '');
    return seen.join(' | ');
  });
  const hit = text.match(WINDOWS_WORDS);
  check(!hit, `${lang} ${what}: no Windows wording${hit ? ` (found "${hit[0]}")` : ''}`);
}

// The font the text is drawn with (to be sure the stand-in is used).
async function fontsUsed(p, selector) {
  const cdp = await p.context().newCDPSession(p);
  await cdp.send('DOM.enable');
  await cdp.send('CSS.enable');
  const { root } = await cdp.send('DOM.getDocument');
  const { nodeId } = await cdp.send('DOM.querySelector', { nodeId: root.nodeId, selector });
  const { fonts } = await cdp.send('CSS.getPlatformFontsForNode', { nodeId });
  return fonts.map((f) => f.familyName);
}

// ---------- the windows ----------

async function mainWindow(browser, lang) {
  const settings = settingsFor(lang);
  const { p, errors, context } = await open(browser, 'index.html', lang, {
    settings_get: settings,
    has_identity: true,
    suggested_name: `${LETTER[lang].date} ${LETTER[lang].sender}`,
    update_known: { version: null, notes: null, updated_from: null },
    main_ready: { pages: [], start_scan: false, show_recent: false },
    main_restore: null,
    part_sizes: [],
    auto_docs: [],
    target_choices: [],
    review_get: review(lang, LETTER[lang]),
    review_set: review(lang, LETTER[lang]),
    hotkey_status: { state: 'active', keys: 'Ctrl+Alt+S' },
    scanner_ip: '192.0.2.41',
    automation_get: { api: false, api_port: 8765, mqtt: false, mqtt_url: '', mqtt_user: '', token: false, connected: false },
    setup_kind: null,
  }, { width: 1280, height: 840 });
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  await p.evaluate((pages) => window.__mock.emit('pages-added', { pages, error: null, profile: 'pdocs' }), INVOICE);
  await p.waitForSelector('#preview:not([hidden])');
  await p.waitForFunction(() => !document.getElementById('reviewBox').hidden
    && [...document.querySelectorAll('#reviewBox input[data-key]')].some((i) => i.value));
  await p.evaluate(() => { ui.sel = 0; render(); document.activeElement.blur(); });
  await p.waitForFunction(() => [...document.images].every((i) => i.complete));
  await p.waitForTimeout(600);
  check((await p.locator('#strip .thumb').count()) === 4, `${lang} main: four thumbnails (two left out)`);
  console.log(`info ${lang} main: fonts ${JSON.stringify(await fontsUsed(p, '#name'))}`);
  await macWording(p, lang, 'main');
  const main = await p.screenshot();

  // the settings, at the cards for text recognition and for the start
  await p.locator('#toSettings').click();
  await p.waitForTimeout(600);
  // the text recognition card (macOS wording) and the start card below it when both fit, else
  // the start card at the bottom
  const placed = await p.evaluate(() => {
    const start = document.getElementById('autostart').closest('.card').getBoundingClientRect();
    const ocr = document.querySelector('h2[data-i18n="settings.ocr.title"]').closest('.card').getBoundingClientRect();
    const head = document.querySelector('header.top').getBoundingClientRect().bottom;
    const box = document.getElementById('viewSettings');
    const scroller = box.scrollHeight > box.clientHeight ? box : document.scrollingElement;
    const both = start.bottom - ocr.top + head + 20 + 20 <= innerHeight;
    // both cards in the middle of the room below the header
    const margin = Math.round((innerHeight - head - (start.bottom - ocr.top)) / 2);
    scroller.scrollTop += both ? ocr.top - head - margin : start.bottom - innerHeight + 20;
    document.activeElement.blur();
    return { both, ocrHeight: Math.round(ocr.height), startHeight: Math.round(start.height), head: Math.round(head) };
  });
  console.log(`info ${lang} settings: ${JSON.stringify(placed)}`);
  await p.waitForTimeout(400);
  const start = await p.evaluate(() => ({
    autostart: document.getElementById('autostart').checked,
    label: document.getElementById('autostart').nextElementSibling.textContent,
    keys: document.getElementById('hotkeyKeys').value,
    state: document.getElementById('hotkeyState').textContent,
    seen: (() => { const r = document.getElementById('hotkeyKeys').getBoundingClientRect(); return r.top > 0 && r.bottom < innerHeight; })(),
  }));
  const t = macStrings(lang);
  check(start.label === t['settings.start.autostart'] && /Anmelden|login/.test(start.label), `${lang} settings: "${start.label}"`);
  check(start.keys === '⌃⌥S', `${lang} settings: shortcut ${start.keys} (${start.state})`);
  check(start.seen, `${lang} settings: the start card in sight`);
  await macWording(p, lang, 'settings');
  console.log(`info ${lang} settings: shortcut fonts ${JSON.stringify(await fontsUsed(p, '#hotkeyState'))}`);
  const settingsShot = await p.screenshot();
  check(errors.length === 0, `${lang} main: no script errors ${errors.join('; ')}`);
  await context.close();
  return { main, settings: settingsShot };
}

async function quickWindow(browser, lang) {
  const settings = settingsFor(lang);
  const receipts = settings.profiles.find((x) => x.id === 'preceipts');
  const tax = settings.favorite_folders[0];
  const q = {
    result: { pages: RECEIPT, error: null, profile: 'preceipts' },
    name: lang === 'de' ? '2026-12-20 Beleg 1' : '2026-12-20 Receipt 1',
    targets: receipts.name, profile: receipts.name, format: 'pdf',
    ocr: true, drop_blank: true, ask: true, parts: [1], note: null, automatic: false, docs: [], profiles: [],
    offer: [
      { target: { kind: 'folder', path: receipts.folder }, name: receipts.name, path: receipts.folder, on: true, own: true },
      { target: { kind: 'folder', path: tax }, name: tax.split('/').pop(), path: tax, on: false, own: false },
    ],
    choices: [], saved: null, collecting: false, direct: false, timeout_secs: 0,
  };
  const { p, errors, context } = await open(browser, 'quick.html', lang, {
    quick_get: q,
    review_get: review(lang, null),
    review_set: review(lang, null),
    quick_review: null,
  }, { width: 460, height: 540 });
  await p.waitForSelector('#targetBox:not([hidden])');
  await p.waitForFunction(() => document.querySelectorAll('#sheets img').length > 0 && [...document.images].every((i) => i.complete));
  // as tall as the page asks for (quick_fit), as the app makes the window
  await p.waitForTimeout(300);
  const asked = await p.evaluate(() => window.__mock.calls.filter(([n]) => n === 'quick_fit').map(([, a]) => a.height));
  const height = Math.max(540, asked.length ? asked[asked.length - 1] : 0);
  await p.setViewportSize({ width: 460, height });
  await p.evaluate(() => document.activeElement.blur());
  await p.waitForTimeout(400);
  const fits = await p.evaluate(() => document.getElementById('save').getBoundingClientRect().bottom <= innerHeight);
  check(fits, `${lang} quick: Save in sight at ${height} px`);
  await macWording(p, lang, 'quick');
  console.log(`info ${lang} quick: fonts ${JSON.stringify(await fontsUsed(p, '#name'))}`);
  const shot = await p.screenshot();
  check(errors.length === 0, `${lang} quick: no script errors ${errors.join('; ')}`);
  await context.close();
  return shot;
}

// ---------- the macOS window frame ----------

// A window of Lectoscan as macOS draws it in dark mode: a 28 px title bar with the traffic
// lights (12 px, 8 px apart) and the title, 10 px corners, a thin light rim and the shadow. The
// window's content is the picture as taken, at 1:1 (only its two lower corners are rounded off).
// The small window cannot be resized: its zoom button is greyed out, as macOS shows it then.
function frameHtml(png, width, height, { zoom = true } = {}) {
  const light = (fill, ring) => `<i style="background:${fill};box-shadow:inset 0 0 0 0.5px ${ring}"></i>`;
  return `<!DOCTYPE html><html><head><meta charset="utf-8"><style>
  html, body { margin: 0; background: transparent; }
  .pad { display: inline-block; padding: 44px 64px 84px; }
  .win { position: relative; width: ${width}px; border-radius: 10px; overflow: hidden; background: #000;
    border: 1px solid rgba(255, 255, 255, 0.16);
    box-shadow: 0 0 0 1px rgba(0, 0, 0, 0.85), 0 10px 24px rgba(0, 0, 0, 0.28), 0 24px 64px rgba(0, 0, 0, 0.42); }
  .bar { position: relative; height: 28px; background: #383838; box-shadow: inset 0 -1px 0 #111111; }
  .lights { position: absolute; left: 8px; top: 8px; display: flex; gap: 8px; }
  .lights i { display: block; width: 12px; height: 12px; border-radius: 50%; }
  .title { position: absolute; inset: 0; display: flex; align-items: center; justify-content: center;
    font: 600 13px/1 Inter, 'Helvetica Neue', sans-serif; letter-spacing: -0.08px; color: rgba(255, 255, 255, 0.85); }
  img { display: block; width: ${width}px; height: ${height}px; }
  </style></head><body><div class="pad"><div class="win">
  <div class="bar"><div class="lights">${light('#ff5f57', '#e0443e')}${light('#febc2e', '#dea123')}${zoom ? light('#28c840', '#1aab29') : light('#4c4c4c', 'rgba(0,0,0,0.25)')}</div>
  <div class="title">Lectoscan</div></div>
  <img src="data:image/png;base64,${png.toString('base64')}">
  </div></div></body></html>`;
}

async function framed(browser, png, size, opts, name) {
  const context = await browser.newContext({ viewport: { width: size.width + 200, height: size.height + 200 }, deviceScaleFactor: 1 });
  const p = await context.newPage();
  await p.setContent(frameHtml(png, size.width, size.height, opts));
  await p.evaluate(() => document.fonts.ready);
  console.log(`info ${name}: title font ${JSON.stringify(await fontsUsed(p, '.title'))}`);
  // the content is the picture as taken: compare it pixel for pixel away from the corners
  const same = await p.evaluate(async () => {
    const img = document.querySelector('img');
    await img.decode();
    const c = new OffscreenCanvas(img.naturalWidth, img.naturalHeight);
    const g = c.getContext('2d');
    g.drawImage(img, 0, 0);
    const r = img.getBoundingClientRect();
    return { x: r.left, y: r.top, w: r.width, h: r.height, nw: img.naturalWidth, nh: img.naturalHeight };
  });
  check(same.w === same.nw && same.h === same.nh && Number.isInteger(same.x) && Number.isInteger(same.y),
    `${name}: content at 1:1 on whole pixels ${JSON.stringify(same)}`);
  const shot = await p.locator('.pad').screenshot({ omitBackground: true });
  await context.close();
  return shot;
}

// ---------- run ----------

// Characters Helvetica lacks (⌃ ⌥ ⌘ ⇧) come on a Mac from the system font: here from Inter,
// its stand-in, which leads the fallback list.
const fc = mkdtempSync(join(tmpdir(), 'macfc-'));
writeFileSync(join(fc, 'fonts.conf'), `<?xml version="1.0"?><!DOCTYPE fontconfig SYSTEM "fonts.dtd"><fontconfig>
  <alias binding="strong"><family>sans-serif</family><prefer><family>Nimbus Sans</family><family>Inter</family></prefer></alias>
  <include ignore_missing="yes">/etc/fonts/fonts.conf</include>
  <alias binding="strong"><family>Nimbus Sans</family><accept><family>Inter</family></accept></alias>
</fontconfig>`);
const browser = await chromium.launch({ args: ['--hide-scrollbars', '--font-render-hinting=none', '--disable-lcd-text'], env: { ...process.env, FONTCONFIG_FILE: join(fc, 'fonts.conf') } });
for (const lang of ['en', 'de']) {
  const { main, settings } = await mainWindow(browser, lang);
  const quick = await quickWindow(browser, lang);
  const size = (png) => ({ width: png.readUInt32BE(16), height: png.readUInt32BE(20) });
  for (const [kind, png, opts] of [['main', main, {}], ['settings', settings, {}], ['quick', quick, { zoom: false }]]) {
    writeFileSync(join(out, `raw-${kind}-${lang}.png`), png);
    writeFileSync(join(out, `mac-${kind}-${lang}.png`), await framed(browser, png, size(png), opts, `mac-${kind}-${lang}`));
  }
}
await browser.close();
console.log(failed ? `${failed} check(s) failed` : 'all checks passed');
process.exit(failed ? 1 : 0);
