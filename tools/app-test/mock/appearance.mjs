// The themes (ui/appearance.js, their blocks in ui/app.css), headless in Chromium with a made-up
// app interface, German and English: the main window with pages and the settings in every theme,
// every other view in black and light, as screenshots, and checks that the choice, the system's preference and a switch at run time show at once.
// Nothing is read or saved, only the calls are recorded.
//
// In the Playwright container (any system, no Lectoscan needed):
//   docker run --rm -v "$PWD:/src" -w /src/tools/app-test/mock mcr.microsoft.com/playwright:v1.66.1-noble \
//     sh -c 'npm i --no-save --no-audit --no-fund playwright@1.66.1 >/dev/null && node appearance.mjs /tmp/shots'
// Screenshots go to the folder given (none without one), named <view>-<theme>-<language>.png.
// Two states of the pages are compared with `node appearance.mjs --compare <before> <after>`: every
// black picture found in both folders has to be the same, pixel by pixel (the settings are compared
// without their appearance card). Exit code 1 when a check fails.

import { readFileSync, readdirSync, mkdirSync, existsSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { chromium } from 'playwright';

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, '../../..');
const ui = join(repo, 'apps/lectoscan/ui');
const comparing = process.argv[2] === '--compare';
const shots = comparing ? '' : process.argv[2] || '';
if (shots) mkdirSync(shots, { recursive: true });
const settings = JSON.parse(readFileSync(join(here, 'settings.json'), 'utf8'));
const texts = (lang) => JSON.parse(readFileSync(join(repo, `crates/lectoscan-app/locales/${lang}.json`), 'utf8'));

// the themes as named by the blocks of app.css; the default has the plain one
const THEMES = ['black', ...[...readFileSync(join(ui, 'app.css'), 'utf8').matchAll(/^:root\[data-theme="(\w+)"\]/gm)].map((m) => m[1])];
const choices = (t) => [...THEMES, 'system'].map((id) => ({ id, name: t[`settings.appearance.${id}`] }));

let failed = 0;
function check(ok, what) {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failed++;
}

// The made-up interface (as in layout.mjs): answers per command, a value or the body of a
// function of the arguments; every call recorded in window.__mock.calls.
function mockInterface(answers) {
  const calls = [];
  const handlers = {};
  window.__mock = {
    calls,
    emit: (name, payload) => (handlers[name] || []).forEach((f) => f({ payload })),
  };
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        calls.push([cmd, JSON.parse(JSON.stringify(args || {}))]);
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
}

// A made-up letter and what is read from it.
const READ = { date: '2026-12-08', sender: 'Musterwerke GmbH', type: 'Rechnung', subject: 'Rechnung Nr. 17' };
const REVIEW = { __fn: `
  const read = ${JSON.stringify(READ)};
  const t = I18N.strings;
  const fields = ['date', 'sender', 'type', 'subject'].map((key) => ({
    key, label: t['review.field.' + key], value: read[key], read: read[key], edited: key === 'subject',
  }));
  return { fields, name: [read.date, read.sender, read.subject].join(' '), edited: true, language: '' };` };
const NAME = '2026-12-08 Musterwerke GmbH Rechnung Nr. 17';
const page = (id, side, blank) => ({ id, sheet: Math.ceil(id / 2), side, width: 1240, height: 1754, rotate: 0, blank });
const PAGES = [page(1, 'front', false), page(2, 'back', true), page(3, 'front', false), page(4, 'back', false)];
// pure white paper: the hardest case on a light background
const PAGE_SVG = `<svg xmlns="http://www.w3.org/2000/svg" width="1240" height="1754" viewBox="0 0 1240 1754">
  <rect width="1240" height="1754" fill="#ffffff"/>
  ${Array.from({ length: 24 }, (_, i) => `<rect x="160" y="${300 + i * 48}" width="${600 + (i * 97) % 300}" height="14" fill="#9ca3af"/>`).join('')}
</svg>`;

const status = (t, more) => ({
  state: 'connected', text: t['status.ready'], scanning: false, progress: null, scansnap_home: false, saving: false,
  device: { model: 'ScanSnap iX1600', firmware: '0T00', pages_total: 148212, roller_sheets: 200000, roller_due: false },
  ...more,
});

async function open(browser, file, lang, choice, answers, size, scheme = 'dark') {
  const t = texts(lang);
  // the pages come from http://page.localhost/ as on Windows
  const context = await browser.newContext({
    viewport: size, deviceScaleFactor: 1, colorScheme: scheme, reducedMotion: 'reduce',
    userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) Lectoscan-mock',
  });
  await context.route('http://page.localhost/**', (r) => r.fulfill({
    contentType: 'image/svg+xml', headers: { 'access-control-allow-origin': '*' }, body: PAGE_SVG,
  }));
  const p = await context.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  // as the app does it (src-tauri/src/appearance.rs)
  await p.addInitScript(`window.LECTOSCAN_APPEARANCE = '${choice}';`);
  await p.addInitScript(mockInterface, {
    i18n: { lang, strings: t, platform: 'windows' },
    status: status(t),
    ocr_languages: { system: 'windows', installed: [{ tag: 'de-DE', name: 'Deutsch' }, { tag: 'en-US', name: 'English' }], missing: [] },
    appearances: choices(t),
    review_get: REVIEW,
    review_set: REVIEW,
    page_marks: { __fn: `return [{ id: 1, marks: [{ key: 'dark', text: ${JSON.stringify(t['mark.dark'])} }] }].filter((m) => args.ids.includes(m.id));` },
    page_frame: { width: 1240, height: 1754, angle: 1.5, quad: [[60, 70], [1180, 60], [1190, 1690], [50, 1700]] },
    ...answers,
  });
  await p.goto(pathToFileURL(join(ui, file)).href);
  return { p, t, errors, context };
}

const mainAnswers = (lang, choice) => {
  const s = { ...JSON.parse(JSON.stringify(settings)), language: lang, appearance: choice };
  return {
    settings_get: s,
    has_identity: true,
    suggested_name: NAME,
    update_known: { version: null, notes: null, updated_from: null },
    main_ready: { pages: [], start_scan: false, show_recent: false },
    part_sizes: [],
    target_choices: [],
    hotkey_status: { state: 'active', keys: 'Ctrl+Alt+S' },
    scanner_ip: '192.0.2.41',
    automation_get: { api: true, api_port: 8765, mqtt: false, mqtt_url: '', mqtt_user: '', token: true, connected: false },
    recent_list: [
      { id: 7, time: 1797000000, title: NAME, profile: 'pdocs', profile_name: 'Dokumente', pages: 2, files: ['/home/test/Scans/a.pdf'], copies: [], destination: 'folder', paperless_task: null, name: `${NAME}.pdf`, folder: '/home/test/Scans/Dokumente', missing: false },
      { id: 6, time: 1796990000, title: 'Beleg', profile: 'preceipts', profile_name: 'Belege', pages: 1, files: ['/home/test/Scans/b.pdf'], copies: [], destination: 'folder', paperless_task: null, name: 'Beleg.pdf', folder: '/home/test/Scans/Belege', missing: true },
    ],
  };
};
const background = (p, sel = 'body') => p.locator(sel).evaluate((e) => getComputedStyle(e).backgroundColor);
const themeOf = (p) => p.evaluate(() => document.documentElement.dataset.theme);
const BODY = { black: 'rgb(0, 0, 0)', light: 'rgb(247, 247, 248)' };
// the views taken in every theme; the others only in black and light
// (ALL_VIEWS=1: every view in every theme)
const EVERY = ['main-pages', 'settings'];
const full = (theme) => theme in BODY || !!process.env.ALL_VIEWS;

async function mainWindow(browser, lang, theme) {
  const shot = async (p, name, whole) => {
    if (!shots || !(full(theme) || EVERY.includes(name))) return;
    await p.waitForFunction(() => [...document.images].every((i) => i.complete));
    await p.waitForTimeout(250);
    if (whole) {
      const height = await p.evaluate((id) => document.getElementById(id).scrollHeight + 120, whole);
      await p.setViewportSize({ width: 1280, height });
    }
    await p.screenshot({ path: join(shots, `${name}-${theme}-${lang}.png`) });
    if (whole) await p.setViewportSize({ width: 1280, height: 840 });
  };
  const { p, t, errors, context } = await open(browser, 'index.html', lang, theme, mainAnswers(lang, theme), { width: 1280, height: 840 });
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  await p.waitForSelector('#msgEmpty:not([hidden])');
  await shot(p, 'main-empty');
  // the notes above the page, as they look together
  await p.evaluate(() => {
    ui.update = { version: '9.9.9', notes: '- Made up', updated_from: null };
    render();
    for (const id of ['banner', 'collectBar', 'rollerBar', 'updateBar', 'updateNotes']) document.getElementById(id).hidden = false;
    document.getElementById('bannerText').textContent = T('error.hotkey', { keys: 'Ctrl+Alt+S' });
    document.getElementById('rollerText').textContent = T('settings.device.roller_hint');
    document.getElementById('updateText').textContent = 'Lectoscan 9.9.9';
    document.getElementById('updateNotes').textContent = '- Made up';
  });
  await shot(p, 'main-notes');
  await p.evaluate(() => { ui.update = { version: null, notes: null, updated_from: null }; for (const id of ['banner', 'collectBar', 'rollerBar', 'updateBar', 'updateNotes']) document.getElementById(id).hidden = true; });
  // while scanning
  await p.evaluate((s) => window.__mock.emit('scanner-state', s), status(t, { scanning: true, text: t['status.scanning'] }));
  await shot(p, 'main-scanning');
  await p.evaluate((s) => window.__mock.emit('scanner-state', s), status(t));
  // pages: the second chosen for joining, the first shown, one left out, one with a hint
  await p.evaluate((pages) => window.__mock.emit('pages-added', { pages, error: null, profile: 'pdocs' }), PAGES);
  await p.waitForSelector('#preview:not([hidden])');
  await p.waitForSelector('#reviewBox:not([hidden])');
  await p.locator('#strip .thumb').nth(0).click();
  await p.locator('#strip .thumb').nth(2).click({ modifiers: ['Control'] });
  await p.locator('#rotate').hover();
  await shot(p, 'main-pages');
  await p.locator('#name').focus();
  await shot(p, 'main-focus');
  // the large view and its frame editor
  await p.mouse.move(5, 5);
  await p.locator('#strip .thumb').nth(0).dblclick();
  await p.waitForSelector('#viewer:not([hidden])');
  await shot(p, 'viewer');
  await p.locator('#vCrop').click();
  await p.waitForSelector('#cCanvas:not([hidden])');
  await shot(p, 'crop');
  const corner = await p.evaluate(() => [...document.getElementById('cCanvas').getContext('2d').getImageData(3, 3, 1, 1).data].slice(0, 3)).catch(() => null);
  if (corner) check((corner[0] > 100) === (await p.evaluate(() => getComputedStyle(document.documentElement).colorScheme === 'light')), `${lang} ${theme} crop: the ground around the page ${corner}`);
  await p.locator('#cCancel').click();
  await p.locator('#vClose').click();
  // settings (the whole page), recent list, profile editor, setup
  await p.evaluate(() => openSettings());
  await p.waitForTimeout(200);
  const choice = p.locator('#appearance');
  if (await choice.count()) {
    check((await choice.inputValue()) === theme, `${lang} ${theme} settings: the choice is shown`);
    const names = await choice.locator('option').allTextContents();
    check(names.length > 2 && names.every(Boolean) && names.join() === choices(t).map((c) => c.name).join(), `${lang} ${theme} settings: ${names.join(', ')}`);
  }
  await shot(p, 'settings', 'viewSettings');
  await p.evaluate(() => { const c = document.getElementById('appearance'); if (c) c.closest('.card').hidden = true; });
  await shot(p, 'settings-rest', 'viewSettings');
  await p.evaluate(() => openEditor({ ...ui.settings.profiles[0] }));
  await p.waitForSelector('#profEdit:not([hidden])');
  await p.evaluate(() => { const e = document.getElementById('peError'); e.textContent = T('after.program_none'); e.hidden = false; });
  await shot(p, 'profile-editor');
  await p.locator('#peAfterBox').scrollIntoViewIfNeeded();
  await shot(p, 'profile-editor-below');
  await p.locator('#peCancel').click();
  await p.evaluate(() => openRecent());
  await p.waitForSelector('#recentList .rrow');
  await shot(p, 'recent');
  await p.evaluate(() => { ui.view = 'setup'; setupStep(1); render(); });
  await shot(p, 'setup');
  check(errors.length === 0, `${lang} ${theme} main: no script errors ${errors.join('; ')}`);
  await context.close();
}

async function quickWindow(browser, lang, theme) {
  const q = {
    result: { pages: PAGES, error: null, profile: 'pdocs' },
    name: NAME, targets: 'Dokumente', profile: 'Dokumente', format: 'pdf',
    ocr: true, drop_blank: true, ask: true, parts: [1], note: null, automatic: false, docs: [], profiles: [],
    offer: [
      { target: { kind: 'folder', path: '/home/test/Scans' }, name: 'Dokumente', path: '/home/test/Scans', on: true, own: true },
      { target: { kind: 'folder', path: '/home/test/Archiv' }, name: 'Archiv', path: '/home/test/Archiv', on: false, own: false },
    ],
    choices: [], saved: null, collecting: true, direct: false, timeout_secs: 0,
  };
  const { p, t, errors, context } = await open(browser, 'quick.html', lang, theme, {
    quick_get: q,
    quick_save: { __fn: 'return { saved: { path: "/home/test/Scans/x.pdf", paths: ["/home/test/Scans/x.pdf"], copies: [], documents: 1, files: [], pages: 2 }, note: null };' },
  }, { width: 460, height: 960 });
  const shot = async (name) => {
    if (!shots) return;
    await p.waitForFunction(() => [...document.images].every((i) => i.complete));
    await p.waitForTimeout(250);
    await p.screenshot({ path: join(shots, `${name}-${theme}-${lang}.png`) });
  };
  await p.waitForSelector('#fieldsWrap:not([hidden])');
  await p.locator('#fieldsWrap summary').click();
  await p.waitForSelector('#fieldsBox:not([hidden]) input[data-key="sender"]');
  await p.evaluate(() => { const e = document.getElementById('error'); e.textContent = T('after.program_none'); e.hidden = false; });
  await shot('quick');
  await p.locator('#save').click();
  await p.waitForSelector('#done:not([hidden])');
  await p.setViewportSize({ width: 460, height: 540 });
  await shot('quick-done');
  await p.evaluate((s) => { document.getElementById('done').hidden = true; showWait(s); }, status(t, { scanning: true, text: t['status.scanning'] }));
  await shot('quick-wait');
  check(errors.length === 0, `${lang} ${theme} quick: no script errors ${errors.join('; ')}`);
  await context.close();
}

// The choice, the system's preference and a change of either, without a reload.
async function switching(browser) {
  const size = { width: 1280, height: 840 };
  for (const [choice, scheme, want] of [
    ['black', 'dark', 'black'], ['black', 'light', 'black'], ['light', 'dark', 'light'],
    ['system', 'dark', 'black'], ['system', 'light', 'light'],
  ]) {
    const { p, context } = await open(browser, 'index.html', 'en', choice, mainAnswers('en', choice), size, scheme);
    check((await themeOf(p)) === want && (await background(p)) === BODY[want], `${choice} on a ${scheme} system: ${want}`);
    await context.close();
  }
  for (const file of ['index.html', 'quick.html']) {
    const { p, errors, context } = await open(browser, file, 'en', 'black', mainAnswers('en', 'black'), size, 'light');
    await p.evaluate(() => window.__mock.emit('appearance-changed', 'light'));
    check((await themeOf(p)) === 'light', `${file}: light at once`);
    await p.reload();
    check((await themeOf(p)) === 'light', `${file}: still light after a reload (language)`);
    await p.evaluate(() => window.__mock.emit('appearance-changed', 'system'));
    await p.emulateMedia({ colorScheme: 'dark' });
    await p.waitForFunction(() => document.documentElement.dataset.theme === 'black');
    await p.emulateMedia({ colorScheme: 'light' });
    await p.waitForFunction(() => document.documentElement.dataset.theme === 'light');
    check(true, `${file}: follows the system live`);
    await p.evaluate(() => window.__mock.emit('appearance-changed', 'black'));
    check((await themeOf(p)) === 'black', `${file}: black again on a light system`);
    check(errors.length === 0, `${file}: no script errors ${errors.join('; ')}`);
    await context.close();
  }
  // the select in the settings stores the choice
  const { p, context } = await open(browser, 'index.html', 'en', 'black', mainAnswers('en', 'black'), size);
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  await p.evaluate(() => openSettings());
  await p.locator('#appearance').selectOption('light');
  await p.waitForFunction(() => window.__mock.calls.some(([n]) => n === 'settings_set'));
  const sent = await p.evaluate(() => window.__mock.calls.find(([n]) => n === 'settings_set')[1].settings);
  check(sent.appearance === 'light' && sent.language === 'en', 'settings: the choice is stored');
  await context.close();
}

// Every black picture of `before` against the one of the same name in `after`.
async function compare(browser, before, after) {
  const p = await (await browser.newContext()).newPage();
  const data = (f) => `data:image/png;base64,${readFileSync(f).toString('base64')}`;
  // the whole settings hold the new card: `settings-rest` is the same view without it
  const names = readdirSync(before).filter((n) => n.includes('-black-') && !n.startsWith('settings-black'));
  for (const n of names) {
    if (!existsSync(join(after, n))) { check(false, `${n}: missing`); continue; }
    const d = await p.evaluate(async ([a, b]) => {
      const load = async (src) => {
        const i = new Image();
        i.src = src;
        await i.decode();
        const c = new OffscreenCanvas(i.width, i.height).getContext('2d');
        c.drawImage(i, 0, 0);
        return c.getImageData(0, 0, i.width, i.height);
      };
      const [x, y] = [await load(a), await load(b)];
      if (x.width !== y.width || x.height !== y.height) return `size ${x.width}x${x.height} / ${y.width}x${y.height}`;
      let diff = 0, most = 0;
      for (let i = 0; i < x.data.length; i += 4) {
        const by = Math.max(...[0, 1, 2].map((k) => Math.abs(x.data[i + k] - y.data[i + k])));
        if (by) diff++;
        most = Math.max(most, by);
      }
      return diff && `${diff} pixels, by up to ${most} of 255`;
    }, [data(join(before, n)), data(join(after, n))]);
    check(d === 0, `${n}: ${d === 0 ? 'identical' : `differs (${d})`}`);
  }
  check(names.length > 0, `${names.length} black pictures compared`);
}

// one raster thread and no partial redraws: the same page gives the same picture every time
const browser = await chromium.launch({ args: ['--num-raster-threads=1', '--disable-partial-raster', '--disable-gpu', '--force-color-profile=srgb'] });
try {
  if (comparing) {
    await compare(browser, process.argv[3], process.argv[4]);
  } else {
    for (const lang of ['de', 'en']) for (const theme of THEMES) {
      await mainWindow(browser, lang, theme);
      if (full(theme)) await quickWindow(browser, lang, theme);
    }
    // the pages from before the setting have nothing to switch (screenshots to compare with)
    if (existsSync(join(ui, 'appearance.js'))) await switching(browser);
  }
} finally {
  await browser.close();
}
console.log(failed ? `${failed} checks failed` : 'all checks passed');
process.exit(failed ? 1 : 0);
