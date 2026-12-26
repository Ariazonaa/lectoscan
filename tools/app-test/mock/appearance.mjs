// The themes (ui/appearance.js, their blocks in ui/app.css), headless in Chromium with a made-up
// app interface, in every language: the main window with pages and each tab of the settings in
// every theme, every other view in black, glass and light, as screenshots; checks that the choice,
// the system's preference and a switch at run time show at once, that every tool with only an icon
// has a name and a tooltip, that the keyboard's focus is visible, and that the smallest window
// holds long texts, many profiles and all fields. Nothing is read or saved, only the calls are
// recorded.
//
// In the Playwright container (any system, no Lectoscan needed):
//   docker run --rm -v "$PWD:/src" -w /src/tools/app-test/mock mcr.microsoft.com/playwright:v1.66.1-noble \
//     sh -c 'npm i --no-save --no-audit --no-fund playwright@1.66.1 >/dev/null && node appearance.mjs /tmp/shots'
// Screenshots go to the folder given (none without one), named <view>-<theme>-<language>.png:
// German, in black English too (ALL_VIEWS=1: every view in every theme and both languages).
// Exit code 1 when a check fails.

import { readFileSync, mkdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { chromium } from 'playwright';

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, '../../..');
const ui = join(repo, 'apps/lectoscan/ui');
const shots = process.argv[2] || '';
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
    is_set_up: true,
    suggested_name: NAME,
    update_known: { version: null, notes: null, updated_from: null },
    main_ready: { pages: [], start_scan: false, show_recent: false },
    part_sizes: [],
    target_choices: [],
    hotkey_status: { state: 'active', keys: 'Ctrl+Alt+S' },
    scanner_ip: '192.0.2.41',
    automation_get: { api: '127.0.0.1:8765', api_port: 8765, mqtt: false, mqtt_url: '', mqtt_user: '', token: true, connected: false },
    airscan_get: { running: false, name: '', port: 0, announced: false, error: null },
    recent_list: [
      { id: 7, time: 1797000000, title: NAME, profile: 'pdocs', profile_name: 'Dokumente', pages: 2, files: ['/home/test/Scans/a.pdf'], copies: [], destination: 'folder', paperless_task: null, name: `${NAME}.pdf`, folder: '/home/test/Scans/Dokumente', missing: false },
      { id: 6, time: 1796990000, title: 'Beleg', profile: 'preceipts', profile_name: 'Belege', pages: 1, files: ['/home/test/Scans/b.pdf'], copies: [], destination: 'folder', paperless_task: null, name: 'Beleg.pdf', folder: '/home/test/Scans/Belege', missing: true },
    ],
  };
};
const background = (p) => p.evaluate(() => getComputedStyle(document.documentElement).backgroundColor);
const themeOf = (p) => p.evaluate(() => document.documentElement.dataset.theme);
const GROUND = { black: 'rgb(0, 0, 0)', light: 'rgb(244, 244, 246)' };
// the views taken in every theme; the others only in these
const TABS = ['general', 'scanner', 'documents', 'automation'];
const EVERY = ['main-pages', ...TABS.map((tab) => `settings-${tab}`)];
const all = !!process.env.ALL_VIEWS;
const full = (theme) => all || ['black', 'glass', 'light'].includes(theme);
const taken = (lang, theme) => shots && (all || lang === 'de' || theme === 'black');

async function mainWindow(browser, lang, theme) {
  const shot = async (p, name) => {
    if (!taken(lang, theme) || !(full(theme) || EVERY.includes(name))) return;
    await p.waitForFunction(() => [...document.images].every((i) => i.complete));
    await p.waitForTimeout(250);
    await p.screenshot({ path: join(shots, `${name}-${theme}-${lang}.png`) });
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
  check((await choice.inputValue()) === theme, `${lang} ${theme} settings: the choice is shown`);
  const names = await choice.locator('option').allTextContents();
  check(names.length > 2 && names.every(Boolean) && names.join() === choices(t).map((c) => c.name).join(), `${lang} ${theme} settings: ${names.join(', ')}`);
  for (const tab of TABS) {
    await p.locator(`#tab-${tab}`).click();
    await p.mouse.move(5, 5);
    await shot(p, `settings-${tab}`);
  }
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
    if (!taken(lang, theme)) return;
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
    check((await themeOf(p)) === want && (await background(p)) === GROUND[want], `${choice} on a ${scheme} system: ${want}`);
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

// The smallest window (900 x 640) with the most in it: many profiles with long names, every field
// read, targets to tick. Save and Scan stay in sight, nothing runs out of the window sideways.
async function smallest(browser, lang) {
  const answers = mainAnswers(lang, 'black');
  const s = answers.settings_get;
  for (let i = 0; i < 14; i++) s.profiles.push({ ...s.profiles[0], id: `x${i}`, name: `Kontoauszüge und Versicherungen ${i}` });
  s.profile = 'x13';
  const { p, errors, context } = await open(browser, 'index.html', lang, 'black', answers, { width: 900, height: 640 });
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  const inSight = (sel) => p.evaluate((q) => {
    const e = document.querySelector(q);
    const r = e.getBoundingClientRect();
    const on = document.elementFromPoint((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    return r.left >= 0 && r.right <= innerWidth && r.top >= 0 && r.bottom <= innerHeight && e.contains(on);
  }, sel);
  check(await inSight('.prof.on'), `${lang} smallest: the chosen one of many profiles in sight`);
  check(await inSight('.status'), `${lang} smallest: the scanner's state in sight`);
  check(await inSight('#scanBtn'), `${lang} smallest: Scan in sight without pages`);
  const many = Array.from({ length: 24 }, (_, i) => page(i + 1, i % 2 ? 'back' : 'front', false));
  await p.evaluate((pages) => window.__mock.emit('pages-added', { pages, error: null, profile: 'pdocs' }), many);
  await p.waitForSelector('#reviewBox:not([hidden]) input[data-key="subject"]');
  // the row at its longest: a page left out, one moved, two chosen for joining
  await p.locator('#strip .thumb').nth(0).click();
  await p.locator('#rotate').click();
  await p.locator('#strip .thumb').nth(2).click({ modifiers: ['Control'] });
  await p.waitForTimeout(100);
  for (const sel of ['#saveBtn', '#scanBtn', '#undo', '#joinStack']) check(await inSight(sel), `${lang} smallest: ${sel} in sight`);
  const at = await p.evaluate(() => {
    const save = document.getElementById('saveBtn').getBoundingClientRect();
    return { wide: [...document.querySelectorAll('.side, .stage, .file, .dock, .tools')].filter((e) => {
      const r = e.getBoundingClientRect();
      return r.right > innerWidth + 1 || (!e.matches('.dock') && e.scrollWidth > e.clientWidth + 1);
    }).map((e) => e.className), long: document.getElementById('file').classList.contains('long'),
    frame: Math.round(document.getElementById('frame').getBoundingClientRect().height), save: Math.round(save.bottom) };
  });
  check(at.wide.length === 0 && at.frame > 200, `${lang} smallest: nothing too wide, room for the page ${JSON.stringify(at)}`);
  if (shots) await p.screenshot({ path: join(shots, `main-smallest-black-${lang}.png`) });
  check(errors.length === 0, `${lang} smallest: no script errors ${errors.join('; ')}`);
  await context.close();
}

// The tools that show only an icon: a name for screen readers and a tooltip in the language; the
// keyboard reaches them, the sidebar and the tabs, and shows where it is.
async function keyboard(browser, lang) {
  const { p, t, context } = await open(browser, 'index.html', lang, 'black', mainAnswers(lang, 'black'), { width: 1280, height: 840 });
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  await p.evaluate((pages) => window.__mock.emit('pages-added', { pages, error: null, profile: 'pdocs' }), PAGES);
  await p.waitForSelector('#preview:not([hidden])');
  const icons = await p.evaluate(() => [...document.querySelectorAll('.icon')].map((b) => [b.id, b.getAttribute('aria-label'), b.title]));
  const known = new Set(Object.values(t));
  check(icons.length === 9 && icons.every(([, name, tip]) => name && name === tip && known.has(tip)), `${lang} icons: named, with a tooltip ${JSON.stringify(icons)}`);
  await p.locator('#toMain').focus();
  const seen = [];
  for (let i = 0; i < 40; i++) {
    await p.keyboard.press('Tab');
    const at = await p.evaluate(() => {
      const e = document.activeElement;
      const c = getComputedStyle(e);
      return { id: e.id || e.className, ring: c.outlineStyle === 'solid' && parseFloat(c.outlineWidth) >= 2 };
    });
    if (at.id === 'saveBtn') { seen.push(at); break; }
    seen.push(at);
  }
  const ids = seen.map((x) => x.id);
  check(['toRecent', 'toSettings', 'prof', 'rotate', 'scanBtn', 'name', 'saveBtn'].every((id) => ids.includes(id)), `${lang} keyboard: reaches ${ids.join(' ')}`);
  check(seen.every((x) => x.ring), `${lang} keyboard: the focus is visible ${seen.filter((x) => !x.ring).map((x) => x.id).join(' ')}`);
  await p.locator('#toSettings').focus();
  await p.keyboard.press('Enter');
  await p.locator('#tab-general').focus();
  await p.keyboard.press('ArrowRight');
  const tab = await p.evaluate(() => [document.activeElement.id, document.getElementById('settingsGrid').getAttribute('aria-labelledby'), document.getElementById('ip').offsetWidth > 0]);
  check(tab.join() === 'tab-scanner,tab-scanner,true', `${lang} keyboard: the arrow keys change the tab ${tab}`);
  await context.close();
}

const browser = await chromium.launch();
try {
  for (const lang of ['de', 'en', 'fr', 'es', 'it']) {
    for (const theme of THEMES) {
      await mainWindow(browser, lang, theme);
      if (full(theme)) await quickWindow(browser, lang, theme);
    }
    await smallest(browser, lang);
    await keyboard(browser, lang);
  }
  await switching(browser);
} finally {
  await browser.close();
}
console.log(failed ? `${failed} checks failed` : 'all checks passed');
process.exit(failed ? 1 : 0);
