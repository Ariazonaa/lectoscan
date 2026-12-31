// Another program at a scanner on USB (ScanSnap Manager), headless in Chromium with a made-up app
// interface (as glass.mjs): said before the scan, during it, and only once when the scan failed.
//
// Run it as glass.mjs. Screenshots go to the folder given (none without one). Exit code 1 when a
// check fails.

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
const texts = JSON.parse(readFileSync(join(repo, 'crates/lectoscan-app/locales/en.json'), 'utf8'));
const rival = texts['usb.rival'].replace('{program}', 'ScanSnap Manager');
const error = `${rival} (Timed out)`;

let failed = 0;
function check(ok, what) {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failed++;
}

function mockInterface(init) {
  const answer = {
    i18n: () => init.i18n,
    status: () => init.view,
    settings_get: () => init.settings,
    is_set_up: () => true,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [], start_scan: false, show_recent: false }),
    suggested_name: () => '2026-12-31',
    part_sizes: () => [],
    target_choices: () => [],
    page_marks: () => [],
    recent_list: () => [],
    scan: () => { throw init.error; },
  };
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        const f = answer[cmd];
        return f ? JSON.parse(JSON.stringify(f(args || {}) ?? null)) : null;
      },
    },
    event: { listen: async () => () => {} },
  };
}

const view = { state: 'connected', text: 'ready', scanning: false, progress: null, scansnap_home: false, saving: false, rival,
  device: { model: 'ScanSnap S1500', usb: true, untested: false } };
const browser = await chromium.launch();
async function open(change) {
  const page = await browser.newPage({ viewport: { width: 1100, height: 760 } });
  page.on('pageerror', (e) => check(false, `script error: ${e.message}`));
  await page.addInitScript(mockInterface, { i18n: { lang: 'en', strings: texts }, settings, error, view: { ...view, ...change } });
  await page.goto(pathToFileURL(join(ui, 'index.html')).href);
  await page.waitForSelector('#viewMain:not([hidden])');
  return page;
}
const shown = async (page) => (await page.locator('#viewMain').innerText()).split(rival).length - 1;

for (const [name, change, times] of [
  ['before', {}, 1],
  ['scanning', { scanning: true, progress: { stage: 'scanning' } }, 1],
  ['away', { state: 'failed', text: error }, 1],
  ['alone', { rival: null }, 0],
]) {
  const page = await open(change);
  const n = await shown(page);
  check(n === times, `${name}: said ${n} times`);
  if (name === 'away') {
    await page.click('#scanBtn');
    await page.waitForTimeout(200);
    check(await shown(page) === 1, 'a failed scan does not say it twice');
    check(await page.locator('#offlineIcon.ic-wifi').count() === 0, 'no Wi-Fi sign for a scanner on USB');
  }
  if (shots) await page.screenshot({ path: join(shots, `rival-${name}.png`) });
  await page.close();
}
await browser.close();
console.log(failed ? `${failed} failed` : 'all ok');
process.exit(failed ? 1 : 0);
