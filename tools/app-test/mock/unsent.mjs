// Documents a server or the NAS did not take yet, headless in Chromium with a made-up app interface
// (as raw-scans.mjs): the list above the recently saved ones, trying at once, throwing away, and what
// the windows say after saving. Nothing is scanned, sent or deleted.
//
// Run as raw-scans.mjs, with unsent.mjs instead. Exit code 1 when a check fails.

import { readFileSync, mkdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { chromium } from 'playwright';
import { faults, recordClicks } from './faults.mjs';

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

// The made-up interface: two documents wait, one for a server and one for the user.
function mockInterface(init) {
  const calls = [];
  const heard = {};
  const doc = (id, more) => ({ id, name: 'Letter.pdf', files: 1, pages: 2, time: 1766400000, target: 'Paperless-ngx', folder: '', reason: 'The server reports an error (503).', next: 1766403600, sending: false, ...more });
  let list = [doc('7-1'), doc('8-2', { name: 'Card_01.jpg', files: 3, target: 'NAS', folder: '\\\\nas.example\\scans\\a rather long folder name\\another one', reason: 'No rights to write into the folder \\\\nas.example\\scans\\a rather long folder name\\another one', next: null })];
  window.__mock = { calls, heard, add: () => { list = [doc('9-1')]; heard['history-changed']({}); } };
  const answer = {
    i18n: () => init.i18n,
    status: () => ({ state: 'connected', text: '', scanning: false, progress: null, scansnap_home: false, saving: false, device: null }),
    settings_get: () => init.settings,
    is_set_up: () => true,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [], start_scan: false, show_recent: false }),
    suggested_name: () => 'Document',
    part_sizes: () => [],
    target_choices: () => [],
    page_marks: () => [],
    recent_list: () => [],
    rescue_info: () => ({ pages: 0, scanned: null }),
    unsent_list: () => list,
    unsent_now: ({ id }) => { list = list.map((u) => (u.id === id ? { ...u, sending: true } : u)); },
    unsent_drop: ({ id }) => { list = list.filter((u) => u.id !== id); },
    unsent_open: () => { throw init.i18n.strings['unsent.gone']; },
    quick_get: () => ({ result: { pages: [], error: null, profile: 'x' }, saved: init.saved }),
  };
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        calls.push([cmd, args || {}]);
        const f = answer[cmd];
        return f ? JSON.parse(JSON.stringify(f(args || {}) ?? null)) : null;
      },
    },
    event: { listen: async (name, f) => { heard[name] = f; return () => {}; } },
  };
}

async function run(browser, lang) {
  const t = texts(lang);
  const context = await browser.newContext({ viewport: { width: 1100, height: 840 }, deviceScaleFactor: 1 });
  const errors = [];
  const saved = { path: null, paths: [], copies: [], documents: 1, sent: false, uploaded: false, failed: false, missed: true, waiting: true, note: t['unsent.again'], files: [], pages: 2, profile: 'x', print: false };
  const open = async (page) => {
    const p = await context.newPage();
    p.on('pageerror', (e) => errors.push(String(e)));
    await p.addInitScript(recordClicks);
    await p.addInitScript(mockInterface, { i18n: { lang, strings: t }, settings: { ...settings, language: lang }, saved });
    await p.goto(pathToFileURL(join(ui, page)).href);
    return p;
  };
  const p = await open('index.html');
  const asked = (name) => p.evaluate((n) => window.__mock.calls.filter(([c]) => c === n).length, name);
  await p.waitForFunction((title) => document.getElementById('toRecent').textContent === title, `${t['recent.title']} (2)`);
  check(true, `${lang}: the button for the list counts them`);
  await p.locator('#toRecent').click();
  const rows = p.locator('#unsentList .rrow');
  check(await rows.count() === 2 && await p.locator('#recentEmpty').isHidden(), `${lang}: both are listed`);
  const shown = await p.locator('#unsentBox').textContent();
  check(!/[{}]|unsent\.|undefined|null/.test(shown), `${lang}: every text is filled in: ${shown}`);
  check(shown.includes(t['unsent.user']) && shown.includes(t['unsent.next'].split('{')[0]), `${lang}: when it is tried again, or that the user is needed`);
  const found = await faults(p);
  check(!found.length, `${lang}: no faults ${found.join('; ')}`);
  const wide = await p.evaluate(() => [...document.querySelectorAll('#unsentBox, #unsentBox *')].filter((e) => e.getBoundingClientRect().right > innerWidth).length);
  check(!wide, `${lang}: everything fits`);
  if (shots) await p.screenshot({ path: join(shots, `unsent-${lang}.png`) });
  const button = (row, name) => rows.nth(row).getByRole('button', { name, exact: true });
  await button(0, t['common.open']).click();
  await rows.nth(0).locator('.err').waitFor();
  check(await rows.nth(0).locator('.err').textContent() === t['unsent.gone'], `${lang}: an error is shown`);
  await button(0, t['unsent.now']).click();
  await p.waitForFunction((s) => document.getElementById('unsentList').textContent.includes(s), t['unsent.sending']);
  check(await button(0, t['unsent.now']).isDisabled(), `${lang}: being sent, it cannot be sent again`);
  await button(1, t['quick.discard']).click();
  check(await asked('unsent_drop') === 0, `${lang}: one click throws nothing away`);
  check(await p.evaluate(() => document.activeElement.dataset.unsent) === 'unsent_drop8-2', `${lang}: the focus stays on the button`);
  await button(1, t['web.review_drop_sure']).click();
  await p.waitForFunction(() => document.querySelectorAll('#unsentList .rrow').length === 1);
  check(await asked('unsent_drop') === 1, `${lang}: the second one does`);
  await p.evaluate(() => ui.unsent = []);
  await p.evaluate(() => renderUnsent());
  check(await p.locator('#unsentBox').isHidden() && await p.locator('#recentEmpty').isVisible(), `${lang}: nothing is shown when nothing waits`);
  check(await p.locator('#toRecent').textContent() === t['recent.title'], `${lang}: nor counted`);
  await p.evaluate(() => window.__mock.add());
  await p.waitForFunction(() => document.querySelectorAll('#unsentList .rrow').length === 1);
  check(true, `${lang}: a new one appears by itself`);
  await p.evaluate((s) => { ui.saved = s; ui.view = 'main'; render(); }, saved);
  check(await p.locator('#savedTitle').textContent() === t['saved.waiting_title'], `${lang}: the main window says that it is not saved yet`);
  const q = await open('quick.html');
  await q.waitForFunction(() => !document.getElementById('done').hidden);
  check(await q.locator('#doneTitle').textContent() === t['saved.waiting_title'], `${lang}: so does the small window`);
  check(await q.locator('#donePaperless').textContent() === t['unsent.again'] && await q.locator('#openPdf').isHidden(), `${lang}: and what happens next`);
  if (shots) await q.screenshot({ path: join(shots, `unsent-quick-${lang}.png`) });
  check(errors.length === 0, `${lang}: no script errors ${errors.join('; ')}`);
  await context.close();
}

const browser = await chromium.launch();
try {
  for (const lang of ['de', 'en', 'fr', 'es', 'it']) await run(browser, lang);
} finally {
  await browser.close();
}
console.log(failed ? `${failed} checks failed` : 'all checks passed');
process.exit(failed ? 1 : 0);
