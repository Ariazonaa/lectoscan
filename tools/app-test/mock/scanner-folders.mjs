// The card for shared folders the scanner saves to by itself (iX1600), headless in Chromium with a
// made-up app interface (as after-save.mjs): hidden for other scanners, adding with a missing
// password, the password never shown again, a refusal by the scanner, deleting. Nothing talks to a
// scanner or a server.
//
// In the Playwright container (any system, no Lectoscan needed):
//   docker run --rm -v "$PWD:/src" -w /src/tools/app-test/mock mcr.microsoft.com/playwright:v1.66.1-noble \
//     sh -c 'npm i --no-save --no-audit --no-fund playwright@1.66.1 >/dev/null && node scanner-folders.mjs /tmp/shots'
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
  const state = { supported: init.supported, folders: [], error: null };
  window.__mock = { calls, state };
  const answer = {
    i18n: () => init.i18n,
    status: () => init.status,
    settings_get: () => init.settings,
    is_set_up: () => true,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [], start_scan: false, show_recent: false }),
    suggested_name: () => '2026-12-20 Dokument 1',
    part_sizes: () => [],
    target_choices: () => [],
    recent_list: () => [],
    raw_scans_info: () => ({ documents: 0, bytes: 0, folder: '' }),
    scanner_folders: () => state,
    scanner_folder_save: (a) => {
      const old = state.folders.find((f) => f.id === a.folder.id);
      if (!a.password && !old) throw init.noPassword;
      const f = { ...a.folder, id: a.folder.id || 'f1', has_password: true, on_panel: false };
      state.folders = state.folders.filter((o) => o.id !== f.id).concat(f);
      return state;
    },
    scanner_folder_delete: (a) => {
      state.folders = state.folders.filter((f) => f.id !== a.id);
      return state;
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
    event: { listen: async () => () => {} },
  };
}

const calls = (p, cmd) => p.evaluate((c) => window.__mock.calls.filter(([n]) => n === c).map(([, a]) => a), cmd);

async function open(browser, lang, supported) {
  const t = texts(lang);
  const s = JSON.parse(JSON.stringify(settings));
  s.language = lang;
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
  const p = await context.newPage();
  p.errors = [];
  p.on('pageerror', (e) => p.errors.push(String(e)));
  await p.addInitScript(mockInterface, {
    i18n: { lang, strings: t },
    status: { state: 'connected', text: '', scanning: false, progress: null, scansnap_home: false, saving: false, device: null },
    settings: s,
    supported,
    noPassword: t['scanfolder.no_password'],
  });
  await p.goto(pathToFileURL(join(ui, 'index.html')).href);
  await p.evaluate(() => openSettings());
  await p.locator('#tab-scanner').click();
  await p.waitForFunction(() => window.__mock.calls.some(([n]) => n === 'scanner_folders'));
  return { t, p, context };
}

async function run(browser, lang) {
  const other = await open(browser, lang, false);
  check(await other.p.locator('#sfCard').isHidden(), `${lang}: no card for another scanner`);
  await other.context.close();

  const { t, p, context } = await open(browser, lang, true);
  await p.waitForSelector('#sfCard:not([hidden])');
  // the iX2500 offers less
  await p.evaluate(() => { window.__mock.state.all_options = false; return refreshScanFolders(); });
  await p.locator('#sfAdd').click();
  const less = await p.evaluate(() => [...document.getElementById('sfDpi').options].map((o) => o.value).join());
  check(less === '150,200,300' && await p.locator('#sfTurn').isHidden(), `${lang}: iX2500: ${less}, no turning`);
  await p.locator('#sfName').press('Escape');
  await p.evaluate(() => { window.__mock.state.all_options = true; return refreshScanFolders(); });
  await p.locator('#sfAdd').click();
  check(await p.locator('#sfDpi option').count() === 4 && await p.locator('#sfTurn').isVisible(), `${lang}: iX1600: all of it`);
  check((await p.locator('#sfWarning').textContent()) === t['scanfolder.warning'], `${lang}: the warning about the password`);
  check((await p.locator('#sfPass').getAttribute('type')) === 'password', `${lang}: the password is not shown`);
  await p.locator('#sfAddress').fill('//192.0.2.10/scans');
  await p.locator('#sfUser').fill('scanner');
  await p.locator('#sfSave').click();
  await p.waitForSelector('#sfEditError:not([hidden])');
  check((await p.locator('#sfEditError').textContent()) === t['scanfolder.no_password'], `${lang}: a missing password is said`);
  if (shots) await p.screenshot({ path: join(shots, `scanner-folder-edit-${lang}.png`) });
  await p.locator('#sfPass').fill('made-up');
  await p.locator('#sfSave').click();
  await p.waitForSelector('#sfEdit', { state: 'hidden' });
  const saved = (await calls(p, 'scanner_folder_save')).pop();
  check(saved.password === 'made-up' && saved.folder.dpi === 300 && saved.folder.drop_blank, `${lang}: handed to the app`);
  check((await p.locator('#sfPass').inputValue()) === '', `${lang}: the field is emptied`);
  check((await p.locator('#sfList small').textContent()).includes(t['scanfolder.waiting']), `${lang}: waiting for the scanner`);

  // changed without a new password: the stored one is kept
  await p.locator('#sfList button').first().click();
  check((await p.locator('#sfPass').getAttribute('placeholder')) === t['settings.auto.unchanged'], `${lang}: a stored password is hinted at`);
  await p.locator('#sfName').fill('Post');
  await p.locator('#sfName').press('Enter');
  await p.waitForSelector('#sfEdit', { state: 'hidden' });
  check((await calls(p, 'scanner_folder_save')).pop().password === null, `${lang}: no password sent`);

  // Escape closes without saving; the scanner's refusal is shown
  await p.evaluate(() => { window.__mock.state.error = 'refused'; });
  await p.locator('#sfAdd').click();
  await p.locator('#sfName').press('Escape');
  check(await p.locator('#sfEdit').isHidden(), `${lang}: Escape closes`);
  await p.evaluate(() => refreshScanFolders());
  check((await p.locator('#sfError').textContent()) === 'refused', `${lang}: the refusal is shown`);
  if (shots) await p.locator('#sfCard').screenshot({ path: join(shots, `scanner-folder-card-${lang}.png`) });
  await p.evaluate(() => { window.__mock.state.error = null; });
  await p.locator('#sfList button').nth(1).click();
  await p.waitForFunction(() => !document.querySelector('#sfList button'));
  check(await p.locator('#sfError').isHidden(), `${lang}: deleted`);
  check(p.errors.length === 0, `${lang}: no script errors ${p.errors.join('; ')}`);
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
