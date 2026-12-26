// The settings' "Scan" shortcut and the profile editor's double feed switch, headless in Chromium
// with a made-up app interface (as after-save.mjs): nothing is registered with the system, the
// calls are only recorded.
//
// In the Playwright container (any system, no Lectoscan needed):
//   docker run --rm -v "$PWD:/src" -w /src/tools/app-test/mock mcr.microsoft.com/playwright:v1.66.1-noble \
//     sh -c 'npm i --no-save --no-audit --no-fund playwright@1.66.1 >/dev/null && node shortcut-double-feed.mjs /tmp/shots'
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

// The made-up interface: the settings as last stored, the shortcut's state as the test sets it
// (window.__hotkey), every call recorded in window.__mock.calls.
function mockInterface(init) {
  const calls = [];
  let stored = init.settings;
  window.__hotkey = { state: 'off', keys: stored.scan_hotkey_keys, error: null };
  window.__mock = { calls };
  const answer = {
    i18n: () => init.i18n,
    status: () => init.status,
    settings_get: () => stored,
    // as the app: a shortcut without Ctrl, Alt or Win is refused
    settings_set: (a) => {
      const keys = a.settings.scan_hotkey_keys;
      if (!/(^|\+)(Ctrl|Alt|Win)\+/.test(keys)) throw init.refused.replace('{keys}', keys);
      stored = a.settings;
      if (stored.scan_hotkey && window.__hotkey.state === 'off') window.__hotkey = { state: 'active', keys, error: null };
      if (!stored.scan_hotkey) window.__hotkey = { state: 'off', keys, error: null };
      window.__hotkey.keys = keys;
      return null;
    },
    hotkey_status: () => window.__hotkey,
    hotkey_pause: () => window.__hotkey,
    is_set_up: () => true,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [], start_scan: false, show_recent: false }),
    suggested_name: () => '2026-12-19 Dokument 4',
    part_sizes: () => [],
    target_choices: () => [],
    recent_list: () => [],
    scanner_ip: () => '192.0.2.10',
    profile_save: (a) => {
      stored = { ...stored, profiles: stored.profiles.map((q) => (q.id === a.profile.id ? a.profile : q)) };
      return stored;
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

async function run(browser, lang) {
  const t = texts(lang);
  const s = JSON.parse(JSON.stringify(settings));
  s.language = lang;
  // as stored by a version without these settings
  delete s.scan_hotkey;
  s.scan_hotkey_keys = 'Ctrl+Alt+S';
  for (const p of s.profiles) delete p.double_feed;
  const context = await browser.newContext({ viewport: { width: 1280, height: 840 }, deviceScaleFactor: 1 });
  const p = await context.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  await p.addInitScript(mockInterface, {
    i18n: { lang, strings: t },
    status: { state: 'connected', text: t['status.ready'], scanning: false, progress: null, scansnap_home: false, saving: false, device: null },
    settings: s,
    refused: t['error.hotkey'],
  });
  await p.goto(pathToFileURL(join(ui, 'index.html')).href);
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);

  // settings: the shortcut is off, Ctrl+Alt+S ready
  await p.evaluate(() => openSettings());
  await p.waitForSelector('#hotkeyOn');
  const ctrl = t['settings.hotkey.ctrl'];
  check(!(await p.locator('#hotkeyOn').isChecked()), `${lang} settings: shortcut off by default`);
  check((await p.locator('#hotkeyKeys').inputValue()) === `${ctrl}+Alt+S`, `${lang} settings: ${ctrl}+Alt+S shown`);
  check((await p.locator('#hotkeyState').textContent()) === '', `${lang} settings: no state while off`);

  await p.locator('#hotkeyOn').click();
  await p.waitForFunction(() => window.__mock.calls.some(([n, a]) => n === 'settings_set' && a.settings.scan_hotkey));
  await p.waitForFunction((want) => document.getElementById('hotkeyState').textContent === want,
    t['settings.hotkey.active'].replace('{keys}', `${ctrl}+Alt+S`));
  check(true, `${lang} settings: switched on, shown as active`);

  // a new shortcut: the field lets the old one go while it has the focus and records the press
  await p.locator('#hotkeyKeys').focus();
  await p.waitForFunction(() => window.__mock.calls.some(([n, a]) => n === 'hotkey_pause' && a.pause === true));
  await p.keyboard.press('Control+Shift+KeyP');
  await p.waitForFunction(() => window.__mock.calls.some(([n, a]) => n === 'settings_set' && a.settings.scan_hotkey_keys === 'Ctrl+Shift+P'));
  check((await p.locator('#hotkeyKeys').inputValue()) === `${ctrl}+${t['settings.hotkey.shift']}+P`, `${lang} settings: the press is recorded`);
  // a modifier alone records nothing yet; Tab still moves on
  const before = (await calls(p, 'settings_set')).length;
  await p.keyboard.press('Alt');
  check((await calls(p, 'settings_set')).length === before, `${lang} settings: a modifier alone is no shortcut`);
  // plain typing is refused with the app's message
  await p.keyboard.press('Shift+KeyS');
  await p.waitForFunction(() => document.getElementById('settingsNote').classList.contains('err'));
  check((await p.locator('#settingsNote').textContent()) === t['error.hotkey'].replace('{keys}', 'Shift+S'),
    `${lang} settings: Shift+S refused with a reason`);
  await p.keyboard.press('Tab');
  await p.waitForFunction(() => window.__mock.calls.some(([n, a]) => n === 'hotkey_pause' && a.pause === false));
  check((await p.locator('#hotkeyKeys').inputValue()) === `${ctrl}+${t['settings.hotkey.shift']}+P`,
    `${lang} settings: the stored shortcut stays after the refusal`);

  // taken by another program: said next to the field
  await p.evaluate(() => { window.__hotkey = { state: 'taken', keys: 'Ctrl+Shift+P', error: 'HotKey already registered' }; renderSettings(); });
  const taken = t['settings.hotkey.taken'].replace('{keys}', `${ctrl}+${t['settings.hotkey.shift']}+P`);
  await p.waitForFunction((want) => document.getElementById('hotkeyState').textContent === want, taken);
  check(await p.locator('#hotkeyState').evaluate((e) => e.classList.contains('err')), `${lang} settings: a taken shortcut is shown as a problem`);
  if (shots) {
    await p.locator('#hotkeyOn').scrollIntoViewIfNeeded();
    await p.screenshot({ path: join(shots, `shortcut-taken-${lang}.png`) });
  }

  // the profile editor: double feed detection on for a profile of an older version
  await p.evaluate(() => openEditor({ ...ui.settings.profiles[0] }));
  await p.waitForSelector('#profEdit:not([hidden])');
  check(await p.locator('#peDouble').isChecked(), `${lang} editor: double feeds detected by default`);
  check((await p.locator('label:has(#peDouble) span').textContent()) === t['profiles.double_feed'], `${lang} editor: its label`);
  if (shots) {
    await p.locator('#peDouble').scrollIntoViewIfNeeded();
    await p.screenshot({ path: join(shots, `editor-double-feed-${lang}.png`) });
  }
  await p.locator('#peDouble').click();
  await p.locator('#peSave').click();
  await p.waitForFunction(() => window.__mock.calls.some(([n]) => n === 'profile_save'));
  const stored = (await calls(p, 'profile_save'))[0].profile;
  check(stored.double_feed === false, `${lang} editor: switched off and stored`);
  await p.evaluate(() => openEditor({ ...ui.settings.profiles[0] }));
  check(!(await p.locator('#peDouble').isChecked()), `${lang} editor: shown off again`);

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
