// Choosing one of several ScanSnaps in the settings, headless in Chromium with a made-up app
// interface (as airscan.mjs): what is plugged in, what the last search found, and what is asked of
// the app. Run it as raw-scans.mjs. Exit code 1 when a check fails.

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
  const state = { chosen: 'usb:ScanSnap iX500', ip: '192.0.2.10' };
  window.__mock = { calls };
  const answer = {
    i18n: () => init.i18n,
    status: () => ({ state: 'connected', text: '', scanning: false, progress: null, scansnap_home: false, saving: false, device: null }),
    settings_get: () => init.settings,
    is_set_up: () => true,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [], start_scan: false, show_recent: false }),
    part_sizes: () => [],
    target_choices: () => [],
    page_marks: () => [],
    scanner_ip: () => state.ip,
    scanner_choice: () => ({ chosen: state.chosen, usb: ['ScanSnap iX1600'] }),
    choose_scanner: ({ choice, ip }) => {
      state.chosen = ip ? 'wifi:TEST1234' : choice;
      if (ip) state.ip = ip;
      return { state: 'connected', text: '', scanning: false };
    },
    search: () => ({ found: ['192.0.2.11', '192.0.2.10'], found_models: ['ScanSnap iX1600', 'ScanSnap iX1300'], other: [] }),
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

const browser = await chromium.launch();
for (const lang of ['de', 'en']) {
  const p = await browser.newPage({ viewport: { width: 1280, height: 840 } });
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  const t = texts(lang);
  await p.addInitScript(mockInterface, { settings: { ...settings, language: lang }, i18n: { lang, strings: t } });
  await p.goto(pathToFileURL(join(ui, 'index.html')).href);
  await p.locator('#toSettings').click();
  await p.locator('#tabs button[data-tab=scanner], #tabs button').filter({ hasText: t['settings.scanner.title'] }).first().click();
  const use = p.locator('#scannerUse');
  await use.waitFor();
  const fill = (key, o) => t[key].replace(/\{(\w+)\}/g, (_, k) => o[k]);
  const options = () => use.locator('option').allTextContents();
  await p.waitForFunction(() => document.querySelectorAll('#scannerUse option').length === 4);
  check((await options()).join('|') === [t['settings.scanner.use_auto'], t['settings.scanner.use_wifi'],
    fill('settings.scanner.use_usb', { model: 'ScanSnap iX1600' }), fill('settings.scanner.use_usb', { model: 'ScanSnap iX500' })].join('|'),
  `${lang}: what is plugged in, and the chosen one that is not: ${(await options()).join(' | ')}`);
  check(await use.inputValue() === 'usb:ScanSnap iX500', `${lang}: the chosen one is shown`);
  await p.locator('#searchBtn').click();
  await p.waitForFunction(() => document.querySelectorAll('#scannerUse option').length === 6);
  check(await p.locator('#ip').inputValue() === '192.0.2.10', `${lang}: the address in use stays when it answers too`);
  await use.selectOption({ label: fill('settings.scanner.use_found', { model: 'ScanSnap iX1600', ip: '192.0.2.11' }) });
  await p.waitForFunction(() => !document.getElementById('scannerUse').disabled && document.getElementById('ip').value === '192.0.2.11');
  const calls = (name) => p.evaluate((n) => window.__mock.calls.filter(([c]) => c === n).map(([, a]) => a), name);
  check(JSON.stringify(await calls('choose_scanner')) === '[{"choice":"wifi","ip":"192.0.2.11"}]', `${lang}: the app is asked for the one at this address`);
  await p.waitForFunction(() => document.getElementById('scannerUse').value === 'wifi 192.0.2.11');
  check(true, `${lang}: and it is shown as chosen`);
  if (shots) await p.screenshot({ path: join(shots, `scanner-choice-${lang}.png`) });
  await use.selectOption('');
  await p.waitForFunction(() => window.__mock.calls.filter(([c]) => c === 'choose_scanner').length === 2);
  check(JSON.stringify((await calls('choose_scanner'))[1]) === '{"choice":"","ip":null}', `${lang}: back to automatic`);
  check(!errors.length, `${lang}: no script errors ${errors.join('; ')}`);
  await p.close();
}
await browser.close();
console.log(failed ? `${failed} failed` : 'all ok');
process.exit(failed ? 1 : 0);
