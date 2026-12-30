// Scanning the backs of a stack after its fronts, with a scanner whose feeder reads one side
// (ui/app.js), headless in Chromium with a made-up app interface (as webdav.mjs, which says how to
// run it): the button is there only then, the pages end up front, back, front, back, and nothing
// is mixed when the numbers differ.
// Screenshots go to the folder given (none without one). Exit code 1 when a check fails.

import { readFileSync, mkdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { chromium } from 'playwright';

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, '../../..');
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
  const handlers = {};
  const view = { state: 'connected', text: 'ok', scanning: false, progress: null, scansnap_home: false, saving: false, device: null, glass: false, one_side: init.oneSide };
  let id = 0;
  window.__mock = { next: 3 };
  const pages = () => Array.from({ length: window.__mock.next }, () => ({ id: ++id, rotate: 0, blank: false, keep: true }));
  const answer = {
    i18n: () => init.i18n,
    status: () => view,
    settings_get: () => init.settings,
    is_set_up: () => true,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [], start_scan: false, show_recent: false }),
    part_sizes: () => [],
    page_marks: () => [],
    target_choices: () => [],
    recent_list: () => [],
    scan: () => { const p = pages(); (handlers['pages-added'] || []).forEach((f) => f({ payload: { pages: p, error: null } })); return null; },
    keep_edits: (args) => { window.__mock.kept = args; return null; },
    pair_backs: ({ fronts, backs }) => (fronts.length === backs.length
      ? fronts.flatMap((f, i) => [f, backs[backs.length - 1 - i]]) : null),
  };
  window.__TAURI__ = {
    core: { invoke: async (cmd, args) => { const f = answer[cmd]; return f ? JSON.parse(JSON.stringify(f(args || {}) ?? null)) : null; } },
    event: { listen: async (name, f) => { (handlers[name] ||= []).push(f); return () => {}; } },
  };
}

async function open(browser, lang, oneSide, duplex = true) {
  const context = await browser.newContext({ viewport: { width: 1000, height: 840 }, deviceScaleFactor: 1 });
  const p = await context.newPage();
  p.errors = [];
  p.on('pageerror', (e) => p.errors.push(String(e)));
  await p.addInitScript(mockInterface, { i18n: { lang, strings: texts(lang) }, settings: { ...settings, language: lang, duplex }, oneSide });
  await p.goto(pathToFileURL(join(repo, 'apps/lectoscan/ui/index.html')).href);
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.view === 'main');
  return p;
}

const ids = (p) => p.evaluate(() => ui.pages.map((x) => x.id));
const browser = await chromium.launch();
for (const lang of ['de', 'en', 'fr', 'es', 'it']) {
  const t = texts(lang);
  const p = await open(browser, lang, true);
  check(await p.locator('#backsBtn').isHidden(), `${lang}: no backs before the fronts`);
  await p.click('#scanBtn');
  await p.waitForSelector('#backs:not([hidden])');
  check(await p.locator('#backsHint').textContent() === t['scan.backs_hint'], `${lang}: it says how to put the stack in`);
  const box = await p.locator('#backsBtn').boundingBox();
  check(box.x >= 0 && box.x + box.width <= 1000 && box.y + box.height <= 840, `${lang}: the button is in the window`);
  if (shots) await p.screenshot({ path: join(shots, `backs-${lang}.png`) });
  await p.click('#backsBtn');
  await p.waitForFunction(() => ui.pages.length === 6 && ui.pages[1].id === 6);
  check(String(await ids(p)) === '1,6,2,5,3,4', `${lang}: front, back, front, back`);
  check(await p.locator('#backsBtn').isHidden(), `${lang}: and then no backs any more`);
  // what a crash must not lose is told to the app as it is shown
  await p.evaluate(() => { ui.pages[1].rot = 90; ui.dropped.push(99); render(); });
  await p.waitForFunction(() => window.__mock.kept && window.__mock.kept.away.length === 1);
  const kept = await p.evaluate(() => window.__mock.kept);
  check(kept.pages.map((x) => `${x.id}:${x.turn}:${x.keep}`).join() === '1:0:true,6:90:true,2:0:true,5:0:true,3:0:true,4:0:true' && kept.away[0] === 99, `${lang}: order and turns are kept for a crash`);
  // the next stack, one back too few
  await p.click('#scanBtn');
  await p.waitForFunction(() => ui.pages.length === 9);
  await p.evaluate(() => { window.__mock.next = 2; });
  await p.click('#backsBtn');
  await p.waitForFunction(() => ui.pages.length === 11 && ui.banner);
  check(String(await ids(p)) === '1,6,2,5,3,4,7,8,9,10,11', `${lang}: other numbers mix nothing`);
  check((await p.evaluate(() => ui.banner)).includes('3'), `${lang}: and it is said`);
  check(!p.errors.length, `${lang}: no script errors ${p.errors.join(' ')}`);
  await p.context().close();
}
for (const [oneSide, duplex, what] of [[false, true, 'a feeder for both sides'], [true, false, 'a profile for fronts']]) {
  const p = await open(browser, 'en', oneSide, duplex);
  await p.click('#scanBtn');
  await p.waitForFunction(() => ui.pages.length === 3);
  await p.waitForTimeout(100);
  check(await p.locator('#backsBtn').isHidden(), `${what}: no such button`);
  // opened after a crash: a page left out stays out, a blank one left in stays in
  const back = await p.evaluate(() => {
    ui.pages = []; ui.settings.drop_blank = true;
    addPages({ pages: [{ id: 50, rotate: 180, blank: false, keep: false }, { id: 51, rotate: 0, blank: true, keep: true }] });
    return [ui.pages[0].rot, [...goneSet()].join()];
  });
  check(String(back) === '180,50', `${what}: pages come back as they were`);
  await p.context().close();
}
await browser.close();
console.log(failed ? `${failed} failed` : 'all ok');
process.exit(failed ? 1 : 0);
