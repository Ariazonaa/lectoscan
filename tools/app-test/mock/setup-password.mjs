// The setup with an iX500, iX100 or iX110 whose Wi-Fi password is not the factory one, headless
// in Chromium with a made-up app interface (as after-save.mjs): the first pairing is refused,
// the password field appears with the factory hint, the typed password is stored and the second
// pairing finishes the setup. Nothing talks to a scanner.
//
// In the Playwright container (any system, no Lectoscan needed):
//   docker run --rm -v "$PWD:/src" -w /src/tools/app-test/mock mcr.microsoft.com/playwright:v1.66.1-noble \
//     sh -c 'npm i --no-save --no-audit --no-fund playwright@1.66.1 >/dev/null && node setup-password.mjs /tmp/shots'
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

// The made-up interface: no identity yet (the setup opens), pairing refused until the password
// "Secret12" was stored, every call recorded in window.__mock.calls.
function mockInterface(init) {
  const calls = [];
  let stored = null;
  let wanted = false;
  window.__mock = { calls };
  const answer = {
    i18n: () => init.i18n,
    status: () => init.status,
    settings_get: () => init.settings,
    is_set_up: () => false,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [], start_scan: false, show_recent: false }),
    suggested_name: () => '2026-12-20 Dokument 1',
    part_sizes: () => [],
    target_choices: () => [],
    recent_list: () => [],
    scanner_ip: () => '192.0.2.10',
    pair_needs_panel: () => false,
    setup_kind: () => 'vens_old',
    scanner_password_wanted: () => wanted,
    scanner_password_set: (a) => {
      stored = a.password;
      wanted = false;
      return null;
    },
    pair: () => {
      if (stored !== 'Secret12') {
        wanted = true;
        throw stored ? init.refusedEntered : init.refusedDefault;
      }
      return { profile_written: true };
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
  const context = await browser.newContext({ viewport: { width: 1280, height: 840 }, deviceScaleFactor: 1 });
  const p = await context.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  await p.addInitScript(mockInterface, {
    i18n: { lang, strings: t },
    status: { state: 'not_paired', text: t['status.not_paired'] || '', scanning: false, progress: null, scansnap_home: false, saving: false, device: null },
    settings: s,
    refusedDefault: t['net.password_default'],
    refusedEntered: t['net.password_entered'],
  });
  await p.goto(pathToFileURL(join(ui, 'index.html')).href);
  await p.waitForSelector('#viewSetup:not([hidden])');
  check(await p.locator('#setupPwBox').isHidden(), `${lang}: no password field before pairing`);
  // the first step names the Wi-Fi password, not a user on a touch panel
  await p.waitForFunction((want) => document.getElementById('setupText').textContent === want, t['setup.start_ix500']);
  check(true, `${lang}: the start text of a scanner without a panel`);
  if (shots) await p.screenshot({ path: join(shots, `setup-start-ix500-${lang}.png`) });

  // first try: the factory password is refused, the field appears with the hint
  await p.locator('#setupPair').click();
  await p.waitForSelector('#setupPwBox:not([hidden])');
  check((await p.locator('#setupError').textContent()) === t['net.password_default'], `${lang}: the refusal is said`);
  check((await p.locator('#setupPwBox span').first().textContent()) === t['setup.password_label'], `${lang}: the field's label`);
  check((await p.locator('#setupPwBox .hint').textContent()) === t['setup.password_hint'], `${lang}: the factory hint`);
  check(await p.locator('#setupPw').evaluate((e) => e === document.activeElement), `${lang}: the field has the focus`);
  check((await p.locator('#setupPw').getAttribute('type')) === 'password', `${lang}: the password is not shown`);
  check((await calls(p, 'scanner_password_set')).length === 0, `${lang}: nothing stored before typing`);
  if (shots) await p.screenshot({ path: join(shots, `setup-password-${lang}.png`) });

  // a wrong one: refused as entered
  await p.locator('#setupPw').fill('wrong');
  await p.locator('#setupPair').click();
  await p.waitForFunction((want) => document.getElementById('setupError').textContent === want, t['net.password_entered']);
  check(true, `${lang}: a wrong password is refused as entered`);

  // the right one, with Enter: stored, paired, done
  await p.locator('#setupPw').fill('Secret12');
  await p.locator('#setupPw').press('Enter');
  await p.waitForFunction((want) => document.getElementById('setupTitle').textContent === want, t['setup.done']);
  const set = await calls(p, 'scanner_password_set');
  check(set.length === 2 && set[1].password === 'Secret12', `${lang}: the password is handed to the app`);
  check(await p.locator('#setupPwBox').isHidden(), `${lang}: the field is gone after pairing`);
  check((await p.locator('#setupPw').inputValue()) === '', `${lang}: and emptied`);
  check((await p.locator('#setupText').textContent()) === t['setup.ready'], `${lang}: ready to scan`);
  if (shots) await p.screenshot({ path: join(shots, `setup-password-done-${lang}.png`) });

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
