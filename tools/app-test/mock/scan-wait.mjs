// The waiting time before a scan (main window, small window, profile editor), headless in Chromium
// with a made-up app interface (as after-save.mjs): nothing is scanned, the calls are only
// recorded and the test plays the app's countdown.
//
// In the Playwright container (any system, no Lectoscan needed):
//   docker run --rm -v "$PWD:/src" -w /src/tools/app-test/mock mcr.microsoft.com/playwright:v1.66.1-noble \
//     sh -c 'npm i --no-save --no-audit --no-fund playwright@1.66.1 >/dev/null && node scan-wait.mjs /tmp/shots'
// Screenshots go to the folder given (none without one). Exit code 1 when a check fails.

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

let failed = 0;
function check(ok, what) {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failed++;
}

// The made-up interface: `scan` stays open until the test ends it (window.__endScan), as the
// app's does; window.__state(...) changes the scanner state and tells the window.
function mockInterface(init) {
  const calls = [];
  const handlers = {};
  let stored = init.settings;
  let status = init.status;
  window.__mock = { calls, emit: (name, payload) => (handlers[name] || []).forEach((f) => f({ payload })) };
  window.__quick = init.quick;
  window.__state = (change) => { status = { ...status, ...change }; window.__mock.emit('scanner-state', status); };
  const answer = {
    i18n: () => init.i18n,
    status: () => status,
    settings_get: () => stored,
    is_set_up: () => true,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [], start_scan: false, show_recent: false }),
    suggested_name: () => '2026-12-23 Dokument 1',
    part_sizes: () => [],
    target_choices: () => [],
    recent_list: () => [],
    page_marks: () => [],
    quick_get: () => window.__quick,
    profile_save: (a) => {
      stored = { ...stored, profiles: stored.profiles.map((q) => (q.id === a.profile.id ? a.profile : q)) };
      return stored;
    },
  };
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        calls.push([cmd, args || {}]);
        if (cmd === 'scan') return new Promise((done) => { window.__endScan = () => done(null); });
        const f = answer[cmd];
        return f ? JSON.parse(JSON.stringify(f(args || {}) ?? null)) : null;
      },
    },
    event: { listen: async (name, f) => { (handlers[name] = handlers[name] || []).push(f); return () => {}; } },
  };
}

const calls = (p, cmd) => p.evaluate((c) => window.__mock.calls.filter(([n]) => n === c).map(([, a]) => a), cmd);
const state = (p, change) => p.evaluate((c) => window.__state(c), change);

async function open(browser, page, lang, size, more) {
  const t = texts(lang);
  const s = JSON.parse(JSON.stringify(settings));
  s.language = lang;
  // as stored by a version without the waiting time
  for (const q of s.profiles) delete q.scan_wait_secs;
  const context = await browser.newContext({ viewport: size, deviceScaleFactor: 1 });
  const p = await context.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  await p.addInitScript(mockInterface, {
    i18n: { lang, strings: t },
    status: { state: 'connected', text: t['status.ready'], scanning: false, progress: null, waiting: null, scansnap_home: false, saving: false, device: null },
    settings: s,
    quick: null,
    ...more,
  });
  await p.goto(pathToFileURL(join(ui, page)).href);
  return { p, t, errors, context };
}

async function main(browser, lang) {
  const { p, t, errors, context } = await open(browser, 'index.html', lang, { width: 1280, height: 840 });
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  const button = p.locator('#scanBtn');
  const left = (n) => t['scan.waiting'].replace('{n}', n);

  await button.click();
  await state(p, { waiting: { left: 10, quick: false } });
  check((await p.locator('#scanningText').textContent()) === left(10), `${lang} main: the countdown is shown`);
  await state(p, { waiting: { left: 9, quick: false } });
  check((await p.locator('#scanningText').textContent()) === left(9), `${lang} main: it counts down`);
  check((await button.textContent()) === t['scan.now'] && await button.isEnabled(), `${lang} main: the button scans now`);
  check(await p.locator('#scanCancel').isVisible() && !(await p.locator('#sweep').isVisible()), `${lang} main: cancel offered, nothing sweeps yet`);
  if (shots) await p.screenshot({ path: join(shots, `wait-main-${lang}.png`) });
  await button.click();
  check((await calls(p, 'scan')).length === 1 && (await calls(p, 'scan_wait'))[0].start === true, `${lang} main: pressed again, starts at once`);
  await state(p, { waiting: null, scanning: true });
  check((await button.textContent()) === t['scan.running'] && !(await button.isEnabled()), `${lang} main: then it scans as always`);
  check(!(await p.locator('#scanCancel').isVisible()) && await p.locator('#sweep').isVisible(), `${lang} main: no cancel for a scan that is not this computer's`);
  await state(p, { scanning: false });
  await p.evaluate(() => window.__endScan());

  // with pages there: the same buttons beside the pages
  await p.evaluate(() => window.__mock.emit('pages-added', { pages: [{ id: 1, sheet: 1, side: 'front', width: 1240, height: 1754, rotate: 0, blank: false }], error: null, profile: 'pdocs' }));
  await button.click();
  await state(p, { waiting: { left: 5, quick: false } });
  check(await p.locator('#preview').isVisible() && await p.locator('#scanCancel').isVisible(), `${lang} main: the pages stay in sight`);
  if (shots) await p.screenshot({ path: join(shots, `wait-pages-${lang}.png`) });
  await p.locator('#scanCancel').click();
  check((await calls(p, 'scan_wait')).at(-1).start === false, `${lang} main: cancelled`);
  await p.evaluate(() => { window.__state({ waiting: null }); window.__endScan(); });
  await p.waitForFunction((w) => document.getElementById('scanBtn').textContent === w, t['scan.add']);
  check(await button.isEnabled(), `${lang} main: ready again`);

  // the profile editor: none by default, stored when chosen
  await p.evaluate(() => openEditor({ ...ui.settings.profiles[0] }));
  const choice = p.locator('#peWait');
  check((await choice.inputValue()) === '0', `${lang} editor: no waiting time by default`);
  await choice.selectOption('10');
  if (shots) { await choice.scrollIntoViewIfNeeded(); await p.screenshot({ path: join(shots, `wait-editor-${lang}.png`) }); }
  await p.locator('#peSave').click();
  await p.waitForFunction(() => window.__mock.calls.some(([n]) => n === 'profile_save'));
  check((await calls(p, 'profile_save'))[0].profile.scan_wait_secs === 10, `${lang} editor: stored`);
  await p.evaluate(() => openEditor({ ...ui.settings.profiles[0] }));
  check((await choice.inputValue()) === '10', `${lang} editor: shown again`);

  check(errors.length === 0, `${lang} main: no script errors ${errors.join('; ')}`);
  await context.close();
}

async function small(browser, lang) {
  const size = { width: 460, height: 420 };
  const waiting = { left: 5, quick: true };
  // a window opened by the shortcut: only the countdown
  {
    const { p, t, errors, context } = await open(browser, 'quick.html', lang, size, {
      status: { state: 'connected', text: '', scanning: false, progress: null, waiting, saving: false },
    });
    await p.waitForSelector('#waitRow:not([hidden])');
    check((await p.locator('#waitText').textContent()) === t['scan.waiting'].replace('{n}', 5), `${lang} small: the countdown is shown`);
    if (shots) await p.screenshot({ path: join(shots, `wait-small-${lang}.png`) });
    await p.locator('#waitNow').click();
    check((await calls(p, 'scan_wait'))[0].start === true, `${lang} small: starts at once`);
    await state(p, { waiting: null, scanning: true });
    check((await p.locator('#waitText').textContent()) === t['scan.running'] && !(await p.locator('#waitRow').isVisible()), `${lang} small: then it scans`);
    check(errors.length === 0, `${lang} small: no script errors ${errors.join('; ')}`);
    await context.close();
  }
  // cancelled with Escape: nothing to show, the window closes
  {
    const { p, context } = await open(browser, 'quick.html', lang, size, {
      status: { state: 'connected', text: '', scanning: false, progress: null, waiting, saving: false },
    });
    await p.waitForSelector('#waitRow:not([hidden])');
    await p.keyboard.press('Escape');
    check((await calls(p, 'scan_wait'))[0].start === false, `${lang} small: Escape cancels`);
    await state(p, { waiting: null });
    await p.waitForFunction(() => window.__mock.calls.some(([n]) => n === 'quick_close'));
    check(true, `${lang} small: then it closes`);
    await context.close();
  }
  // unsaved pages of an earlier scan: the countdown covers them, a typed name survives a cancel
  {
    const { p, errors, context } = await open(browser, 'quick.html', lang, size, {
      quick: {
        name: 'Dokument', profile: 'Dokumente', targets: 'Scans', format: 'pdf', ocr: true, drop_blank: true,
        result: { pages: [{ id: 1, sheet: 1, side: 'front', width: 1240, height: 1754, rotate: 0, blank: false }], error: null, profile: 'pdocs' },
      },
    });
    await p.waitForSelector('#open:not([hidden])');
    await p.waitForFunction(() => document.getElementById('name').value === 'Dokument');
    await p.locator('#name').fill('Mein Name');
    // a countdown of the main window is not this window's
    await state(p, { waiting: { left: 5, quick: false } });
    check(await p.locator('#open').isVisible(), `${lang} small: the main window's countdown leaves it alone`);
    await state(p, { waiting });
    await p.evaluate(() => window.__mock.emit('quick-update', null));
    await state(p, { waiting: { left: 4, quick: true } });
    check(await p.locator('#wait').isVisible() && !(await p.locator('#open').isVisible()), `${lang} small: the countdown covers the pages`);
    await state(p, { waiting: null });
    check(await p.locator('#open').isVisible() && (await p.locator('#name').inputValue()) === 'Mein Name', `${lang} small: cancelled, pages and typed name are back`);
    check(errors.length === 0, `${lang} small: no script errors ${errors.join('; ')}`);
    await context.close();
  }
}

const browser = await chromium.launch();
try {
  for (const lang of ['de', 'en', 'fr', 'es', 'it']) { await main(browser, lang); await small(browser, lang); }
} finally {
  await browser.close();
}
console.log(failed ? `${failed} checks failed` : 'all checks passed');
process.exit(failed ? 1 : 0);
