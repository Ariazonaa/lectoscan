// The card *Other scanners* (network scanners through AirScan; Linux: SANE too), headless in Chromium with a made-up app interface (as
// webdav.mjs, which says how to run it): hidden where the system has no SANE, searching, choosing
// a scanner and a paper size, back to the ScanSnap, what a failed search says, and the way there
// from the setup.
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

function mockInterface(init) {
  const calls = [];
  const sane = { supported: init.supported, chosen: null, paper: 'a4' };
  window.__mock = { calls, missing: false };
  const answer = {
    i18n: () => init.i18n,
    status: () => ({ state: 'not_paired', text: '', scanning: false, progress: null, scansnap_home: false, saving: false, device: null }),
    settings_get: () => init.settings,
    is_set_up: () => !!sane.chosen,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [], start_scan: false, show_recent: false }),
    part_sizes: () => [],
    target_choices: () => [],
    recent_list: () => [],
    sane_view: () => sane,
    sane_search: () => {
      if (window.__mock.missing) throw init.missing;
      return [{ name: 'lectoscan-escl:http://192.0.2.7:80/eSCL#ab-1', label: 'HP Office 1' }, { name: 'epson2:libusb:001:004', label: 'Epson V39' }];
    },
    sane_choose: ({ scanner }) => {
      sane.chosen = scanner;
      return { state: scanner ? 'connected' : 'not_paired', text: '', scanning: false, progress: null, device: null };
    },
    sane_paper: ({ paper }) => { sane.paper = paper; return null; },
  };
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        calls.push([cmd, args || {}]);
        const f = answer[cmd];
        return f ? JSON.parse(JSON.stringify(f(args || {}) ?? null)) : null;
      },
    },
    event: { listen: async () => () => {} },
  };
}

async function open(browser, lang, supported) {
  const t = texts(lang);
  const context = await browser.newContext({ viewport: { width: 1000, height: 840 }, deviceScaleFactor: 1 });
  const p = await context.newPage();
  p.errors = [];
  p.on('pageerror', (e) => p.errors.push(String(e)));
  await p.addInitScript(mockInterface, {
    i18n: { lang, strings: t }, settings: { ...settings, language: lang }, supported, missing: t['sane.missing'],
  });
  await p.goto(pathToFileURL(join(ui, 'index.html')).href);
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.view === 'setup');
  return p;
}

async function run(browser, lang) {
  const t = texts(lang);
  const p = await open(browser, lang, true);
  const says = (want) => p.waitForFunction((w) => document.getElementById('saneText').textContent === w, want, { timeout: 5000 })
    .then(() => true, () => false);
  const last = (name) => p.evaluate((n) => window.__mock.calls.filter(([c]) => c === n).map(([, a]) => a).pop(), name);

  if (shots) await p.screenshot({ path: join(shots, `sane-setup-${lang}.png`) });
  await p.locator('#setupSane').click();
  check(await says(t['sane.found'].replace('{n}', '2')), `${lang}: the setup leads to the card and searches`);
  check(await p.locator('#saneCard').isVisible(), `${lang}: the card is there`);
  await p.locator('#saneUse').selectOption('lectoscan-escl:http://192.0.2.7:80/eSCL#ab-1');
  check(await says(t['status.connected']), `${lang}: a chosen scanner connects`);
  const { scanner } = await last('sane_choose');
  check(scanner.label === 'HP Office 1' && scanner.name === 'lectoscan-escl:http://192.0.2.7:80/eSCL#ab-1', `${lang}: the name and the label are kept`);
  await p.locator('#sanePaper').selectOption('letter');
  await p.waitForFunction(() => window.__mock.calls.some(([c]) => c === 'sane_paper'));
  check((await last('sane_paper')).paper === 'letter', `${lang}: the paper size`);
  if (shots) await p.locator('#saneCard').screenshot({ path: join(shots, `sane-card-${lang}.png`) });

  await p.locator('#saneUse').selectOption('');
  await p.waitForFunction(() => window.__mock.calls.filter(([c]) => c === 'sane_choose').length === 2);
  check((await last('sane_choose')).scanner === null, `${lang}: back to the ScanSnap`);
  await p.evaluate(() => { window.__mock.missing = true; });
  await p.locator('#saneSearch').click();
  check(await says(t['sane.missing']), `${lang}: says that SANE is not installed`);
  check(await p.locator('#saneSearch').isEnabled(), `${lang}: and can search again`);
  check(p.errors.length === 0, `${lang}: no script errors ${p.errors.join(' | ')}`);
  await p.context().close();

  const other = await open(browser, lang, false);
  const there = await other.locator('#setupSane').isVisible();
  await other.evaluate(async () => { await openSettings(); showTab('scanner'); });
  check(!there && !(await other.locator('#saneCard').isVisible()), `${lang}: not there without SANE`);
  await other.context().close();
}

const browser = await chromium.launch();
for (const lang of ['de', 'en', 'fr', 'es', 'it']) await run(browser, lang);
await browser.close();
if (failed) { console.log(`${failed} checks failed`); process.exit(1); }
console.log('all ok');
