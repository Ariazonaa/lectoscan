// Pages that were not saved when Lectoscan ended, headless in Chromium with a made-up app interface
// (as raw-scans.mjs): the notice in the main window, opening them and throwing them away. Nothing is
// scanned or deleted.
//
// Run as raw-scans.mjs, with rescue.mjs instead. Exit code 1 when a check fails.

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

// The made-up interface: three pages of an earlier run. Opened ones arrive as an event, as in the app.
function mockInterface(init) {
  const calls = [];
  const heard = {};
  let lost = { pages: 3, scanned: 1766400000, cut: true };
  window.__mock = { calls };
  const answer = {
    i18n: () => init.i18n,
    status: () => ({ state: 'connected', text: '', scanning: false, progress: null, scansnap_home: false, saving: false, device: null }),
    settings_get: () => init.settings,
    is_set_up: () => true,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [], start_scan: false, show_recent: false }),
    suggested_name: () => '2026-12-27 Dokument 4',
    part_sizes: () => [],
    target_choices: () => [],
    page_marks: () => [],
    recent_list: () => [],
    rescue_info: () => lost,
    rescue_drop: () => { lost = { pages: 0, scanned: null }; },
    rescue_open: () => {
      lost = { pages: 0, scanned: null };
      const pages = [21, 22, 23].map((id, i) => ({ id, sheet: i + 1, side: 'front', width: 1240, height: 1748, rotate: 0, blank: false }));
      heard['pages-added']({ payload: { pages, error: null, profile: init.settings.profile } });
    },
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
  const context = await browser.newContext({ viewport: { width: 1280, height: 840 }, deviceScaleFactor: 1 });
  const errors = [];
  const open = async () => {
    const p = await context.newPage();
    p.on('pageerror', (e) => errors.push(String(e)));
    await p.addInitScript(mockInterface, { i18n: { lang, strings: t }, settings: { ...settings, language: lang } });
    await p.goto(pathToFileURL(join(ui, 'index.html')).href);
    await p.locator('#rescueBar').waitFor();
    return p;
  };
  const asked = (p, name) => p.evaluate((n) => window.__mock.calls.filter(([c]) => c === n).length, name);

  let p = await open();
  const text = await p.locator('#rescueText').textContent();
  check(text.startsWith(t['rescue.text'].split('{n}')[0] + '3') && !text.includes('{'), `${lang}: ${text}`);
  check(text.endsWith(t['rescue.cut']), `${lang}: says that sheets may be missing`);
  if (shots) await p.screenshot({ path: join(shots, `rescue-${lang}.png`) });
  await p.locator('#rescueOpen').click();
  await p.waitForFunction(() => ui.pages.length === 3);
  await p.waitForFunction(() => ui.rescue.pages === 0);
  check(await p.locator('#rescueBar').isHidden(), `${lang}: opened, and the notice is gone`);
  check(await p.evaluate(() => JSON.stringify(keptOrder())) === '[[21,0],[22,0],[23,0]]', `${lang}: all pages to save`);
  await p.close();

  p = await open();
  await p.evaluate(() => { ui.pages.push({ id: 5, rot: 0, blank: false, keep: false }); render(); });
  check(await p.locator('#rescueBar').isHidden(), `${lang}: not while other pages are in the window`);
  await p.evaluate(() => { ui.pages = []; render(); });
  await p.locator('#rescueDrop').click();
  check(await asked(p, 'rescue_drop') === 0, `${lang}: one click throws nothing away`);
  await p.getByRole('button', { name: t['web.review_drop_sure'], exact: true }).click();
  await p.waitForFunction(() => ui.rescue.pages === 0);
  check(await asked(p, 'rescue_drop') === 1 && await p.locator('#rescueBar').isHidden(), `${lang}: thrown away`);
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
