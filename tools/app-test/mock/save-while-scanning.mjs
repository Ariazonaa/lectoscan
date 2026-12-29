// A stack that arrives while the main window still saves the one before, headless in Chromium with
// a made-up app interface (as airscan.mjs): its pages stay, the saved ones go. Run it as
// raw-scans.mjs. Exit code 1 when a check fails.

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
  const heard = {};
  window.__mock = { calls, heard };
  const answer = {
    i18n: () => init.i18n,
    status: () => ({ state: 'connected', text: '', scanning: false, progress: null, scansnap_home: false, saving: false, device: null }),
    settings_get: () => init.settings,
    is_set_up: () => true,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [{ pages: init.first, error: null, profile: '' }], start_scan: false, show_recent: false }),
    suggested_name: () => 'Brief',
    part_sizes: () => [2],
    target_choices: () => [],
    page_marks: () => [],
    scanner_ip: () => '192.0.2.10',
    // ends when the test says so
    save_pdf: () => new Promise((ok) => { window.__mock.done = ok; }),
  };
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        calls.push([cmd, JSON.parse(JSON.stringify(args || {}))]);
        const f = answer[cmd];
        return f ? JSON.parse(JSON.stringify((await f(args || {})) ?? null)) : null;
      },
    },
    event: { listen: async (name, f) => { heard[name] = f; return () => {}; } },
  };
}

const page = (id) => ({ id, sheet: id, side: 'front', width: 1240, height: 1748, rotate: 0, blank: false });
const saved = { path: 'D:\\Scans\\Brief.pdf', paths: ['D:\\Scans\\Brief.pdf'], copies: [], documents: 1, sent: false, uploaded: false, failed: false, missed: false, note: null, files: ['D:\\Scans\\Brief.pdf'], pages: 2, profile: '', print: false, waiting: 0, asks: 0 };
const browser = await chromium.launch();
const p = await browser.newPage({ viewport: { width: 1280, height: 840 } });
const errors = [];
p.on('pageerror', (e) => errors.push(String(e)));
await p.addInitScript(mockInterface, { settings: { ...settings, language: 'en' }, i18n: { lang: 'en', strings: texts('en') }, first: [page(1), page(2), page(3)] });
await p.goto(pathToFileURL(join(ui, 'index.html')).href);
await p.waitForFunction(() => ui.pages.length === 3 && document.getElementById('name').value);
const ids = () => p.evaluate(() => ui.pages.map((x) => x.id));
const send = (name, payload) => p.evaluate(([n, x]) => window.__mock.heard[n]({ payload: x }), [name, payload]);
// the third one is taken out by the user
await p.evaluate(() => { const [x] = ui.pages.splice(2, 1); ui.dropped.push(x.id); render(); });
await p.evaluate(() => { save(); });
await p.waitForFunction(() => window.__mock.done);
await send('pages-added', { pages: [page(4), page(5)], error: null, profile: '' });
await p.evaluate((s) => window.__mock.done({ saved: s, done: [1, 2], error: null }), saved);
await p.waitForFunction(() => !ui.saving);
check(JSON.stringify(await ids()) === '[4,5]', `the stack that came meanwhile stays: ${await ids()}`);
const calls = await p.evaluate(() => window.__mock.calls);
const sent = calls.find(([c]) => c === 'save_pdf')[1];
check(JSON.stringify([sent.order.map(([id]) => id), sent.leftOut]) === '[[1,2],[3]]', `saved and left out: ${JSON.stringify(sent.order)} ${sent.leftOut}`);
check(!calls.some(([c]) => c === 'discard'), 'the window throws nothing away itself');
check(!await p.evaluate(() => ui.saved) && await p.evaluate(() => ui.dropped.length) === 0, 'and the new stack can be saved next');
// saved while the window was closed and opened again
await send('pages-saved', [4]);
check(JSON.stringify(await ids()) === '[5]', `saved elsewhere: gone here, the rest stays: ${await ids()}`);
// a save without anything new ends as before
await p.evaluate(() => { window.__mock.done = null; save(); });
await p.waitForFunction(() => window.__mock.done);
await p.evaluate((s) => window.__mock.done({ saved: s, done: [5], error: null }), saved);
await p.waitForFunction(() => !ui.saving);
check((await ids()).length === 0 && await p.evaluate(() => !!ui.saved), 'nothing new: it says that it is saved');
check(!errors.length, `no script errors ${errors.join('; ')}`);
await browser.close();
console.log(failed ? `${failed} failed` : 'all ok');
process.exit(failed ? 1 : 0);
