// Notifications on the phone (main window, settings), headless in Chromium with a made-up app
// interface: the fields of each service, the test message, and that the secret is not shown again.
// Nothing is sent.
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

function mockInterface(init) {
  const calls = [];
  let push = { service: 'off', server: '', to: '', saved: false, has_token: false };
  window.__mock = { calls };
  const answer = {
    i18n: () => init.i18n,
    status: () => ({ state: 'connected', text: '', scanning: false, progress: null, device: null }),
    settings_get: () => init.settings,
    is_set_up: () => true,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [], start_scan: false, show_recent: false }),
    push_get: () => push,
    push_set: (a) => { push = { ...a.push, has_token: !!a.token || push.has_token }; return push; },
    push_test: (a) => { if (!a.token && !push.has_token) throw 'made-up refusal'; return null; },
  };
  window.__TAURI__ = {
    core: { invoke: async (cmd, args) => {
      calls.push([cmd, args || {}]);
      const f = answer[cmd];
      return f ? JSON.parse(JSON.stringify(f(args || {}) ?? null)) : null;
    } },
    event: { listen: async () => () => {} },
  };
}

async function run(browser, lang) {
  const t = texts(lang);
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 } });
  const p = await context.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  await p.addInitScript(mockInterface, { i18n: { lang, strings: t }, settings: { ...settings, language: lang } });
  await p.goto(pathToFileURL(join(ui, 'index.html')).href);
  await p.evaluate(() => openSettings());
  await p.locator('#tab-automation').click();
  await p.waitForFunction(() => window.__mock.calls.some(([n]) => n === 'push_get'));
  check(await p.locator('#pushFields').isHidden() && await p.locator('#pushTest').isHidden(), `${lang}: off, nothing to fill in`);
  const shown = { ntfy: [true, true, true], pushover: [false, true, false], gotify: [true, false, false], telegram: [false, true, false], discord: [false, false, false] };
  for (const [service, want] of Object.entries(shown)) {
    await p.selectOption('#pushService', service);
    const is = await Promise.all(['#pushServerRow', '#pushToRow', '#pushTopicHint'].map((id) => p.locator(id).isVisible()));
    const label = (await p.locator('#pushTokenLabel').textContent()).trim();
    check(is.join() === want.join() && label && !label.includes('push.'), `${lang}: ${service}: ${is}, "${label}"`);
  }
  await p.selectOption('#pushService', 'pushover');
  await p.locator('#pushTo').fill('user');
  await p.locator('#pushTest').click();
  await p.waitForSelector('#pushError:not([hidden])');
  check(await p.locator('#pushError').textContent() === 'made-up refusal', `${lang}: a refusal is said`);
  await p.locator('#pushToken').fill('made-up');
  await p.locator('#pushTest').click();
  await p.waitForFunction((x) => document.getElementById('pushNote').textContent === x, t['push.sent']);
  if (shots) await p.locator('#pushSave').locator('xpath=ancestor::section').screenshot({ path: join(shots, `push-${lang}.png`) });
  await p.locator('#pushSave').click();
  await p.waitForFunction((x) => document.getElementById('pushToken').placeholder === x, t['settings.auto.unchanged']);
  check(await p.locator('#pushToken').inputValue() === '', `${lang}: stored, the field is empty again`);
  await p.selectOption('#pushService', 'telegram');
  check(await p.locator('#pushToken').getAttribute('placeholder') === '', `${lang}: another service has no stored secret`);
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
