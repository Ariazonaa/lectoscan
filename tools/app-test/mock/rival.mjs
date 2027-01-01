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
  window.quits = [];
  window.events = {};
  const answer = {
    i18n: () => init.i18n,
    status: () => {
      const current = init.view;
      if (current.finishing) init.view = { ...current, ending: false, rival: null, rival_program: null };
      return current;
    },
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
        if (cmd === 'end_scansnap_home') {
          window.quits.push(args);
          return new Promise((resolve, reject) => {
            window.finish = () => resolve({ ...init.view, rival: null, rival_program: null, state: 'failed', text: 'Timed out', usb_restart: !!args.program });
            window.refuse = () => reject('Cannot quit ScanSnap Home');
          });
        }
        const f = answer[cmd];
        return f ? JSON.parse(JSON.stringify(f(args || {}) ?? null)) : null;
      },
    },
    event: { listen: async (name, f) => { window.events[name] = f; return () => {}; } },
  };
}

const view = { state: 'connected', text: 'ready', scanning: false, progress: null, scansnap_home: false, saving: false, rival, rival_program: 'ScanSnap Manager',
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
  ['alone', { rival: null, rival_program: null }, 0],
  ['offline', { state: 'failed', text: 'Timed out' }, 1],
  ['finished', { ending: true, finishing: true }, 0],
  ['reopened', { ending: true }, 1],
  ['reconnecting', { ending: true, rival: null, rival_program: null }, 0],
  ['restart', { state: 'failed', text: 'Timed out', rival: null, rival_program: null, usb_restart: true }, 0],
  ['returned', { quit_error: 'ScanSnap Manager keeps starting again' }, 1],
  ['home', { rival: rival.replace('Manager', 'Home'), rival_program: 'ScanSnap Home' }, 0],
  ['busy', { state: 'busy', scansnap_home: true, rival: null, rival_program: null }, 0],
]) {
  const page = await open(change);
  if (name === 'finished') await page.waitForTimeout(100);
  const n = await shown(page);
  check(n === times, `${name}: said ${n} times`);
  if (name === 'away') {
    await page.click('#scanBtn');
    await page.waitForTimeout(200);
    check(await shown(page) === 1, 'a failed scan does not say it twice');
    check(await page.locator('#offlineIcon.ic-wifi').count() === 0, 'no Wi-Fi sign for a scanner on USB');
  }
  if (shots) await page.screenshot({ path: join(shots, `rival-${name}.png`) });
  const quit = page.locator('#endRival:visible, #endSsh:visible');
  const offered = !['alone', 'scanning', 'restart', 'finished', 'reconnecting'].includes(name);
  check(await quit.count() === Number(offered), name + ' quit visibility');
  if (name === 'restart') {
    check((await page.locator('#msgOffline').innerText()).includes(texts['usb.restart']), 'restart reminder after reload');
    check(await page.locator('#offlineIcon.ic-wifi').count() === 0, 'still USB after quitting');
  } else if (name === 'reconnecting') {
    const scan = page.locator('#scanBtn');
    check(await scan.isDisabled() && await page.locator('#statusText').textContent() === texts['usb.reconnecting']
      && (await page.locator('#msgEmpty').innerText()).includes(texts['usb.reconnecting']), 'explains the wait to reconnect');
  } else if (name === 'reopened') {
    check(await quit.isDisabled() && await page.locator('#scanBtn').isDisabled(), 'no second quit or scan after reload');
  } else if (offered && await quit.count()) {
    if (name === 'returned') check((await page.locator('#msgEmpty').innerText()).includes('keeps starting again'), 'restart error after reload');
    const manager = !['home', 'busy'].includes(name);
    check(await quit.textContent() === (manager ? 'Quit ScanSnap Manager' : 'Quit ScanSnap Home'), name + ' label');
    await quit.evaluate((b) => { b.click(); b.click(); });
    const calls = await page.evaluate(() => window.quits);
    check(calls.length === 1 && (calls[0]?.program === 'ScanSnap Manager') === manager && await quit.isDisabled(), name + ' once and right program');
    if (name === 'home') {
      await page.evaluate(() => window.refuse());
      check((await page.locator('#msgEmpty').innerText()).includes('Cannot quit'), 'refusal visible on start screen');
      check(await quit.isEnabled(), 'can retry');
      await page.evaluate(() => window.events['scanner-state']({ payload: {
        state: 'failed', text: 'Timed out', scanning: false, rival: null, rival_program: null,
      } }));
      check(!(await page.locator('#viewMain').innerText()).includes('Cannot quit'), 'quit error expires with the program');
    } else {
      await page.evaluate(() => window.finish());
      check(await quit.count() === 0, name + ' fresh state');
      if (name !== 'busy') check((await page.locator('#msgOffline').innerText()).includes(texts['usb.restart']), name + ' restart hint');
    }
  }
  await page.close();
}
await browser.close();
console.log(failed ? `${failed} failed` : 'all ok');
process.exit(failed ? 1 : 0);
