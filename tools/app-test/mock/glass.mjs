// The hint that the scanner's glass may be dirty, headless in Chromium with a made-up app interface
// (as raw-scans.mjs): the switch in the settings (off by default), the line in the main window, put
// off with Later, back only once the glass was clean in between.
//
// In the Playwright container (any system, no Lectoscan needed):
//   docker run --rm -v "$PWD:/src" -w /src/tools/app-test/mock mcr.microsoft.com/playwright:v1.66.1-noble \
//     sh -c 'npm i --no-save --no-audit --no-fund playwright@1.66.1 >/dev/null && node glass.mjs /tmp/shots'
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
  let stored = init.settings;
  window.__mock = { calls };
  const answer = {
    i18n: () => init.i18n,
    status: () => ({ state: 'connected', text: '', scanning: false, progress: null, scansnap_home: false, saving: false, device: init.device }),
    settings_get: () => stored,
    settings_set: ({ settings: s }) => { stored = s; },
    is_set_up: () => true,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [], start_scan: false, show_recent: false }),
    suggested_name: () => '2026-12-23 Dokument 1',
    part_sizes: () => [],
    target_choices: () => [],
    page_marks: () => [],
    recent_list: () => [],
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

async function run(browser, lang) {
  const t = texts(lang);
  const s = JSON.parse(JSON.stringify(settings));
  s.language = lang;
  delete s.glass_check; // as stored by a version without it
  const device = {
    model: 'ScanSnap iX1600', untested: false, firmware: '0V00', pages_total: 2160, roller_sheets: 200000,
    roller_due: false, glass_dirty: false, old_name: false, pinned: false,
  };
  const context = await browser.newContext({ viewport: { width: 1280, height: 840 }, deviceScaleFactor: 1 });
  const p = await context.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  await p.addInitScript(mockInterface, { i18n: { lang, strings: t }, settings: s, device });
  await p.goto(pathToFileURL(join(ui, 'index.html')).href);
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings && ui.conn && ui.conn.device);
  const dirty = (on) => p.evaluate((d) => { ui.conn.device = { ...ui.conn.device, glass_dirty: d }; render(); }, on);
  const bar = p.locator('#glassBar');

  check(!(await bar.isVisible()), `${lang}: nothing while the glass is clean`);
  await dirty(true);
  check(await bar.isVisible() && (await bar.textContent()).includes(t['glass.dirty']), `${lang}: the hint is shown`);
  const box = await bar.boundingBox();
  check(box.x >= 0 && box.x + box.width <= 1280, `${lang}: it fits the window`);
  if (shots) await p.screenshot({ path: join(shots, `glass-main-${lang}.png`) });
  await p.locator('#glassLater').click();
  check(!(await bar.isVisible()), `${lang}: put off`);
  await dirty(true);
  check(!(await bar.isVisible()), `${lang}: not again for the same dirt`);
  await dirty(false);
  await dirty(true);
  check(await bar.isVisible(), `${lang}: shown again after the glass was clean`);

  await p.evaluate(() => openSettings());
  await p.locator('#tab-scanner').click();
  const box2 = p.locator('#glassCheck');
  check(!(await box2.isChecked()), `${lang}: off by default`);
  await box2.click();
  await p.waitForFunction(() => window.__mock.calls.some(([c]) => c === 'settings_set'));
  const sent = await p.evaluate(() => window.__mock.calls.filter(([c]) => c === 'settings_set').pop()[1]);
  check(sent.settings.glass_check === true, `${lang}: switched on`);
  await box2.scrollIntoViewIfNeeded();
  if (shots) await p.screenshot({ path: join(shots, `glass-settings-${lang}.png`) });
  check(errors.length === 0, `${lang}: no script errors ${errors.join('; ')}`);
  await context.close();
}

const browser = await chromium.launch();
for (const lang of ['de', 'en', 'fr', 'es', 'it']) await run(browser, lang);
await browser.close();
console.log(failed ? `${failed} checks failed` : 'all checks passed');
process.exit(failed ? 1 : 0);
