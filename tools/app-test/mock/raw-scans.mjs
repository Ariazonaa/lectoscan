// Original scans kept after saving, headless in Chromium with a made-up app interface (as
// airscan.mjs): the card in the settings (off by default, what is kept, deleting) and working on a
// saved document again from the recently saved list. Nothing is scanned, kept or deleted.
//
// In the Playwright container (any system, no Lectoscan needed):
//   docker run --rm -v "$PWD:/src" -w /src/tools/app-test/mock mcr.microsoft.com/playwright:v1.66.1-noble \
//     sh -c 'npm i --no-save --no-audit --no-fund playwright@1.66.1 >/dev/null && node raw-scans.mjs /tmp/shots'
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

const FOLDER = 'C:\\Users\\beispiel\\AppData\\Roaming\\Lectoscan\\raw-scans';

// The made-up interface: two documents, the first kept as scanned (a front and a blank back).
// `window.__late` runs while its pages are prepared.
function mockInterface(init) {
  const calls = [];
  const gone = new Set();
  let stored = init.settings;
  let kept = { folder: init.folder, documents: 3, bytes: 46_200_000 };
  window.__mock = { calls };
  const entry = (id, name, raw) => ({
    id, time: 1766400000, title: name, profile: stored.profile, profile_name: 'Dokumente', pages: 2,
    files: [`D:\\Scans\\${name}.pdf`], copies: [], destination: 'folder', paperless_task: null,
    name: `${name}.pdf`, folder: 'D:\\Scans', missing: false, ...(raw ? { raw } : {}),
  });
  const answer = {
    i18n: () => init.i18n,
    status: () => ({ state: 'connected', text: '', scanning: false, progress: null, scansnap_home: false, saving: false, device: null }),
    settings_get: () => stored,
    settings_set: ({ settings: s }) => {
      if (stored.raw_keep && !s.raw_keep) kept = { ...kept, documents: 0, bytes: 0 };
      stored = s;
    },
    is_set_up: () => true,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [], start_scan: false, show_recent: false }),
    suggested_name: () => '2026-12-22 Dokument 4',
    part_sizes: () => [],
    target_choices: () => [],
    page_marks: () => [],
    scanner_ip: () => '192.0.2.10',
    recent_list: () => [entry(2, 'Musterbrief', true), entry(1, 'Alter Brief', false)].filter((e) => !gone.has(e.id)),
    recent_delete: ({ id }) => { gone.add(id); },
    recent_again: () => {
      if (window.__late) window.__late();
      return [
        { id: 11, sheet: 1, side: 'front', width: 1240, height: 1748, rotate: 90, blank: false },
        { id: 12, sheet: 1, side: 'back', width: 1240, height: 1748, rotate: 0, blank: true },
      ];
    },
    raw_scans_info: () => kept,
    raw_scans_delete: () => (kept = { ...kept, documents: 0, bytes: 0 }),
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
  // as stored by a version without them
  for (const k of ['raw_keep', 'raw_days', 'raw_limit_mb']) delete s[k];
  const context = await browser.newContext({ viewport: { width: 1280, height: 840 }, deviceScaleFactor: 1 });
  const p = await context.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  await p.addInitScript(mockInterface, { i18n: { lang, strings: t }, settings: s, folder: FOLDER });
  await p.goto(pathToFileURL(join(ui, 'index.html')).href);
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  const calls = (name) => p.evaluate((n) => window.__mock.calls.filter(([c]) => c === n).map(([, a]) => a), name);
  const info = (want) => p.waitForFunction((w) => document.getElementById('rawInfo').textContent === w, want, { timeout: 5000 })
    .then(() => true, () => false);
  const shot = async (name) => { if (shots) await p.screenshot({ path: join(shots, `raw-${name}-${lang}.png`) }); };
  const fill = (text, values) => Object.entries(values).reduce((x, [k, v]) => x.replace(`{${k}}`, v), text);

  // the settings
  await p.evaluate(() => openSettings());
  await p.locator('#tab-documents').click();
  check(!(await p.locator('#rawKeep').isChecked()), `${lang}: off by default`);
  check(await p.locator('#rawDays').isDisabled() && await p.locator('#rawLimit').isDisabled(), `${lang}: no choices while off`);
  check(await info(fill(t['settings.raw.kept'], { n: 3, mb: 46, folder: FOLDER })), `${lang}: says how many are kept and where`);
  check(await p.getByText(t['settings.raw.deleted']).isVisible(), `${lang}: says that switching it off deletes them`);
  await p.locator('#rawKeep').click();
  await p.waitForFunction(() => !document.getElementById('rawDays').disabled);
  check((await calls('settings_set')).pop().settings.raw_keep === true, `${lang}: switched on`);
  await p.locator('#rawDays').selectOption('7');
  await p.waitForFunction(() => ui.settings.raw_days === 7);
  await p.locator('#rawLimit').selectOption('5000');
  await p.waitForFunction(() => ui.settings.raw_limit_mb === 5000);
  await p.locator('#rawDelete').scrollIntoViewIfNeeded();
  await shot('settings');
  await p.locator('#rawDelete').click();
  check(await info(fill(t['settings.raw.none'], { folder: FOLDER })), `${lang}: all deleted, and it says so`);
  check(await p.locator('#rawDelete').isDisabled(), `${lang}: nothing left to delete`);
  check((await calls('raw_scans_delete')).length === 1, `${lang}: deleted once`);

  // the list
  await p.evaluate(() => openRecent());
  const again = p.getByRole('button', { name: t['recent.again'], exact: true });
  await again.first().waitFor();
  check(await again.count() === 1, `${lang}: only the kept document can be worked on again`);
  await shot('recent');
  // Delete asks once more, in place
  const del = p.getByRole('button', { name: t['recent.delete'], exact: true });
  await del.nth(1).click();
  const sure = p.getByRole('button', { name: t['recent.delete_sure'], exact: true });
  check(await sure.count() === 1 && !(await calls('recent_delete')).length, `${lang}: one click on Delete deletes nothing`);
  check(await sure.evaluate((b) => b === document.activeElement), `${lang}: and it keeps the focus`);
  await shot('delete');
  await sure.press('Enter');
  await p.waitForFunction(() => document.querySelectorAll('.rrow').length === 1);
  check((await calls('recent_delete'))[0]?.id === 1 && await again.count() === 1, `${lang}: the second one deletes this document`);
  // a scan's pages came into the window meanwhile: they are never mixed
  await p.evaluate(() => { window.__late = () => { ui.pages.push({ id: 5, rot: 0, blank: false, keep: false }); }; });
  await again.click();
  await p.getByText(t['recent.again_pages']).waitFor();
  check(JSON.stringify(await calls('discard')) === '[{"ids":[11,12]}]', `${lang}: pages that came meanwhile stay alone`);
  await p.evaluate(() => { window.__late = null; });
  await again.click();
  await p.getByText(t['recent.again_pages']).waitFor();
  check((await calls('recent_again')).length === 1, `${lang}: refused while pages wait in the window`);
  await p.evaluate(() => { ui.pages = []; });
  await again.click();
  await p.waitForFunction(() => ui.view === 'main' && ui.pages.length === 2);
  check(await p.evaluate(() => JSON.stringify(keptOrder())) === '[[11,90],[12,0]]', `${lang}: turns as saved, the saved blank page stays in`);
  await p.waitForTimeout(100);
  check(await p.locator('#name').inputValue() === 'Musterbrief', `${lang}: under its name`);
  await shot('again');
  check(errors.length === 0, `${lang}: no script errors ${errors.join('; ')}`);
  await context.close();
}

const browser = await chromium.launch();
try {
  for (const lang of ['de', 'en']) await run(browser, lang);
} finally {
  await browser.close();
}
console.log(failed ? `${failed} checks failed` : 'all checks passed');
process.exit(failed ? 1 : 0);
