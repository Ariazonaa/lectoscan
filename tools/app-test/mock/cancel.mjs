// Cancelling a running scan (main window, small window), headless in Chromium with a made-up app
// interface (as scan-wait.mjs): nothing is scanned, the calls are recorded and the test plays the
// app's answers.
//
// Run it as scan-wait.mjs. Screenshots go to the folder given (none without one). Exit code 1 when
// a check fails.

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

// `scan` stays open until the test ends it (window.__endScan); window.__state(...) changes the
// scanner state and tells the window.
function mockInterface(init) {
  const calls = [];
  const handlers = {};
  let status = init.status;
  window.__mock = { calls, emit: (name, payload) => (handlers[name] || []).forEach((f) => f({ payload })) };
  window.__quick = init.quick;
  window.__state = (change) => { status = { ...status, ...change }; window.__mock.emit('scanner-state', status); };
  const answer = {
    i18n: () => init.i18n,
    status: () => status,
    settings_get: () => init.settings,
    is_set_up: () => true,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [], start_scan: false, show_recent: false }),
    suggested_name: () => '2026-12-23 Dokument 1',
    part_sizes: () => [],
    target_choices: () => [],
    recent_list: () => [],
    page_marks: () => [],
    pair_backs: ({ fronts, backs }) => (fronts.length === backs.length ? fronts.flatMap((f, i) => [f, backs[backs.length - 1 - i]]) : null),
    quick_get: () => window.__quick,
  };
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        calls.push([cmd, args || {}]);
        if (cmd === 'scan') return new Promise((done) => { window.__endScan = () => done(null); });
        if (cmd === 'scan_cancel' && window.__broken) throw new Error('made up');
        const f = answer[cmd];
        return f ? JSON.parse(JSON.stringify(f(args || {}) ?? null)) : null;
      },
    },
    event: { listen: async (name, f) => { (handlers[name] = handlers[name] || []).push(f); return () => {}; } },
  };
}

const calls = (p, cmd) => p.evaluate((c) => window.__mock.calls.filter(([n]) => n === c).map(([, a]) => a), cmd);
const state = (p, change) => p.evaluate((c) => window.__state(c), change);
const pages = (ids) => ids.map((id) => ({ id, sheet: id, side: 'front', width: 1240, height: 1754, rotate: 0, blank: false }));
const feeding = (id, asked = false, finish = false) => ({ waiting: null, scanning: true, progress: { stage: finish ? 'between' : 'scanning' }, cancel: { id, asked, finish } });
const over = { scanning: false, progress: null, cancel: null };

async function open(browser, page, lang, size, more = {}) {
  const t = texts(lang);
  const s = JSON.parse(JSON.stringify(settings));
  s.language = lang;
  s.duplex = true;
  const context = await browser.newContext({ viewport: size, deviceScaleFactor: 1 });
  const p = await context.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  const status = { state: 'connected', text: t['status.ready'], scanning: false, progress: null, cancel: null, waiting: null,
    scansnap_home: false, saving: false, device: null, one_side: true };
  await p.addInitScript(mockInterface, { i18n: { lang, strings: t }, settings: s, quick: null, ...more, status: { ...status, ...more.status } });
  await p.goto(pathToFileURL(join(ui, page)).href);
  return { p, t, errors, context };
}

// the end of a scan as the app tells it
const end = (p, result) => p.evaluate(([o, r]) => {
  window.__state(o);
  window.__mock.emit('pages-added', { pages: [], error: null, profile: 'pdocs', cancelled: true, ...r });
  if (window.__endScan) window.__endScan();
}, [over, result]);

async function main(browser, lang) {
  const { p, t, errors, context } = await open(browser, 'index.html', lang, { width: 1280, height: 840 });
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  const button = p.locator('#scanBtn');
  const cancel = p.locator('#scanCancel');
  const said = (id) => p.locator(id).textContent();

  check(await cancel.isHidden(), `${lang}: nothing to cancel`);
  // an empty feeder's message of the scan before
  await p.evaluate((e) => window.__mock.emit('pages-added', { pages: [], error: e, profile: 'pdocs', cancelled: false }), t['error.feeder_empty'] || 'empty');
  await button.click();
  await state(p, feeding(7));
  check(await cancel.isVisible() && await cancel.isEnabled(), `${lang}: the running scan can be cancelled`);
  if (shots) await p.screenshot({ path: join(shots, `cancel-main-${lang}.png`) });
  // twice in one go, before the app answers
  await p.evaluate(() => { const b = document.getElementById('scanCancel'); b.click(); b.click(); });
  const asked = await calls(p, 'scan_cancel');
  check(asked.length === 1 && asked[0].id === 7, `${lang}: one click is enough, two are one: ${JSON.stringify(asked)}`);
  check(await cancel.isDisabled() && await said('#scanningText') === t['scan.cancelling'] && await said('#statusText') === t['scan.cancelling'], `${lang}: it says so at once`);
  // the state from before the click does not take it back
  await state(p, feeding(7));
  check(await cancel.isDisabled(), `${lang}: still cancelling`);
  await state(p, feeding(7, true));
  if (shots) await p.screenshot({ path: join(shots, `cancelling-main-${lang}.png`) });
  await end(p, {});
  await p.waitForFunction((w) => document.getElementById('scanBtn').textContent === w, t['scan.start']);
  check(await p.locator('#banner').isHidden() && await button.isEnabled() && await cancel.isHidden(), `${lang}: no page, no error: ready again`);

  // the next scan: a new number, started by the button; a click that does not arrive
  await state(p, feeding(8));
  check(await cancel.isEnabled(), `${lang}: the next scan is not the cancelled one`);
  await p.evaluate(() => { window.__broken = true; });
  await cancel.click();
  await p.waitForFunction(() => !document.getElementById('scanCancel').disabled);
  check(true, `${lang}: a click that failed can be made again`);
  await p.evaluate(() => { window.__broken = false; });
  await cancel.click();
  await end(p, { pages: pages([1, 2, 3]), error: t['scan.cancelled_kept'] });
  check(await said('#bannerText') === t['scan.cancelled_kept'] && await p.locator('#strip').isVisible(), `${lang}: the pages so far are there and it says so`);
  check(await p.evaluate(() => ui.pages.length) === 3, `${lang}: all three`);

  // the backs: cancelled before the first one they can still come
  await p.locator('#backsBtn').click();
  await state(p, feeding(9));
  check(await cancel.isVisible(), `${lang}: the backs can be cancelled`);
  await cancel.click();
  await state(p, feeding(9, true));
  if (shots) await p.screenshot({ path: join(shots, `cancelling-pages-${lang}.png`) });
  const box = await p.evaluate(() => {
    const [a, b] = ['scanBtn', 'scanCancel'].map((id) => document.getElementById(id).getBoundingClientRect());
    return a.right <= b.left + 1 && b.right <= innerWidth && a.height < 60;
  });
  check(box, `${lang}: both buttons have room`);
  await end(p, {});
  await p.waitForSelector('#backsBtn:visible');
  check(await p.evaluate(() => ui.backs === null && ui.fronts.length === 3), `${lang}: the backs can be scanned again`);
  await p.locator('#backsBtn').click();
  await state(p, feeding(10));
  await cancel.click();
  await end(p, { pages: pages([11, 12]), error: t['scan.cancelled_kept'] });
  await p.waitForTimeout(100);
  check(await said('#bannerText') === t['scan.cancelled_kept'], `${lang}: some of the backs: what is said is that it was cancelled`);
  check(await p.evaluate(() => ui.pages.map((x) => x.id).join()) === '1,2,3,11,12', `${lang}: no page lost`);

  // the iX100 waits for another sheet: that is finished, not cancelled
  await p.locator('#scanBtn').click();
  await state(p, feeding(11, false, true));
  check(await cancel.textContent() === t['collect.finish'] && await said('#statusText') === t['scan.between'], `${lang}: between two sheets it can be finished`);
  if (shots) await p.screenshot({ path: join(shots, `between-${lang}.png`) });
  await state(p, feeding(11));
  check(await cancel.textContent() === t['common.cancel'] && await said('#statusText') === t['status.scanning'], `${lang}: the next sheet came`);
  await state(p, feeding(11, false, true));
  await cancel.click();
  check(await said('#statusText') === t['scan.finishing'] && await cancel.isDisabled(), `${lang}: it says that it ends`);
  await state(p, { ...feeding(11), cancel: { id: 11, asked: true, finish: false, runs_out: true } });
  check(await said('#statusText') === t['scan.runs_out'], `${lang}: the stack runs out`);
  if (shots) await p.screenshot({ path: join(shots, `out-${lang}.png`) });
  await end(p, { cancelled: false });

  // the scanner is done, or a phone scans: nothing to cancel
  await state(p, { scanning: true, progress: { stage: 'preparing', done: 1, total: 4 }, cancel: null });
  check(await cancel.isHidden(), `${lang}: not once the pages are prepared`);
  check(errors.length === 0, `${lang}: no script errors ${errors.join('; ')}`);
  await context.close();
}

async function small(browser, lang) {
  const size = { width: 460, height: 420 };
  const { p, t, errors, context } = await open(browser, 'quick.html', lang, size, { status: feeding(4) });
  const cancel = p.locator('#scanCancel');
  await cancel.waitFor();
  check(await p.locator('#waitText').textContent() === t['scan.running'] && await p.locator('#waitRow').isHidden(), `${lang} small: cancel is there while it scans`);
  if (shots) await p.screenshot({ path: join(shots, `cancel-small-${lang}.png`) });
  await p.evaluate(() => { const b = document.getElementById('scanCancel'); b.click(); b.click(); });
  const asked = await calls(p, 'scan_cancel');
  check(asked.length === 1 && asked[0].id === 4, `${lang} small: once`);
  check(await cancel.isDisabled() && await p.locator('#waitText').textContent() === t['scan.cancelling'], `${lang} small: it says so`);
  await state(p, feeding(4));
  check(await cancel.isDisabled(), `${lang} small: still cancelling`);
  if (shots) await p.screenshot({ path: join(shots, `cancelling-small-${lang}.png`) });
  await state(p, feeding(5));
  check(await cancel.isEnabled(), `${lang} small: the next scan is another one`);
  await state(p, feeding(5, false, true));
  check(await cancel.textContent() === t['collect.finish'] && await p.locator('#waitText').textContent() === t['scan.between'], `${lang} small: between two sheets it is finished, not cancelled`);
  if (shots) await p.screenshot({ path: join(shots, `between-small-${lang}.png`) });
  await state(p, feeding(5));
  check(await cancel.textContent() === t['common.cancel'], `${lang} small: the next sheet came`);
  await state(p, { ...feeding(5), cancel: { id: 5, asked: true, finish: false, runs_out: true } });
  check(await p.locator('#waitText').textContent() === t['scan.runs_out'], `${lang} small: the stack runs out`);
  if (shots) await p.screenshot({ path: join(shots, `out-small-${lang}.png`) });
  await state(p, feeding(5, false, true));
  await cancel.click();
  check(await p.locator('#waitText').textContent() === t['scan.finishing'], `${lang} small: it says that it ends`);
  await state(p, { progress: { stage: 'preparing', done: 1, total: 2 }, cancel: null });
  check(await cancel.isHidden(), `${lang} small: not once the pages are prepared`);
  check(errors.length === 0, `${lang} small: no script errors ${errors.join('; ')}`);
  await context.close();

  // more pages for a collected document, cancelled: the document is back with the typed name
  const quick = { name: 'Dokument', profile: 'Dokumente', targets: 'Scans', format: 'pdf', ocr: true, drop_blank: true, collecting: true,
    result: { pages: pages([1]), error: null, profile: 'pdocs', cancelled: false } };
  const c = await open(browser, 'quick.html', lang, size, { quick });
  await c.p.waitForSelector('#open:not([hidden])');
  await c.p.waitForFunction(() => document.getElementById('name').value === 'Dokument');
  await c.p.locator('#name').fill('Mein Name');
  await state(c.p, feeding(6));
  await c.p.locator('#scanCancel').click();
  await state(c.p, over);
  await c.p.evaluate(() => window.__mock.emit('quick-update', null));
  await c.p.waitForSelector('#open:not([hidden])');
  check(await c.p.locator('#wait').isHidden() && await c.p.locator('#name').inputValue() === 'Mein Name', `${lang} small: the collected document is back`);
  check(c.errors.length === 0, `${lang} small: no script errors ${c.errors.join('; ')}`);
  await c.context.close();
}

const browser = await chromium.launch();
try {
  for (const lang of ['de', 'en', 'fr', 'es', 'it']) { await main(browser, lang); await small(browser, lang); }
} finally {
  await browser.close();
}
console.log(failed ? `${failed} checks failed` : 'all checks passed');
process.exit(failed ? 1 : 0);
