// PaddleOCR in the settings, headless in Chromium with a made-up app interface (as raw-scans.mjs):
// loading it with its progress, a failed download, switching between it and the system's text
// recognition, deleting it. Nothing is downloaded.
//
// In the Playwright container (any system, no Lectoscan needed):
//   docker run --rm -v "$PWD:/src" -w /src/tools/app-test/mock mcr.microsoft.com/playwright:v1.66.1-noble \
//     sh -c 'npm i --no-save --no-audit --no-fund playwright@1.66.1 >/dev/null && node paddle.mjs /tmp/shots'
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
  const stored = init.settings;
  const heard = {};
  let ready = false;
  const info = () => ({ ready, active: ready && stored.ocr_engine === 'paddle' });
  window.__mock = { calls, tell: (name, payload) => heard[name]({ payload }) };
  const answer = {
    i18n: () => init.i18n,
    status: () => ({ state: 'connected', text: '', scanning: false, progress: null, scansnap_home: false, saving: false, device: null }),
    settings_get: () => stored,
    settings_set: ({ settings }) => { Object.assign(stored, settings); },
    is_set_up: () => true,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [], start_scan: false, show_recent: false }),
    suggested_name: () => '2026-12-23 Dokument 4',
    part_sizes: () => [],
    target_choices: () => [],
    page_marks: () => [],
    recent_list: () => [],
    ocr_languages: () => ({ system: init.system, installed: init.system === 'missing' ? [] : [{ tag: 'de-DE', name: 'Deutsch' }, ...(window.__mock.added || [])], missing: [] }),
    text_models_info: info,
    text_models_fetch: () => new Promise((done, fail) => {
      window.__mock.finish = (error) => {
        if (error) return fail(error);
        ready = true;
        stored.ocr_engine = 'paddle';
        return done(info());
      };
    }),
    text_models_remove: () => { ready = false; stored.ocr_engine = 'system'; return info(); },
  };
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        calls.push([cmd, args || {}]);
        const f = answer[cmd];
        return f ? JSON.parse(JSON.stringify((await f(args || {})) ?? null)) : null;
      },
    },
    event: { listen: async (name, f) => { heard[name] = f; return () => {}; } },
  };
}

async function run(browser, lang, system) {
  const t = texts(lang);
  const s = JSON.parse(JSON.stringify(settings));
  s.language = lang;
  delete s.ocr_engine; // as stored by a version without it
  const context = await browser.newContext({ viewport: { width: 1280, height: 840 }, deviceScaleFactor: 1 });
  const p = await context.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  await p.addInitScript(mockInterface, { i18n: { lang, strings: t }, settings: s, system });
  await p.goto(pathToFileURL(join(ui, 'index.html')).href);
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  const at = `${lang}/${system}`;
  const text = (want) => p.waitForFunction((w) => document.getElementById('ocrLoadText').textContent === w, want, { timeout: 5000 })
    .then(() => true, () => false);
  const shot = async (name) => {
    if (!shots) return;
    await p.locator('#ocrPaddle').evaluate((e) => e.closest('section').scrollIntoView({ block: 'center' }));
    await p.screenshot({ path: join(shots, `paddle-${name}-${lang}-${system}.png`) });
  };

  await p.evaluate(() => openSettings());
  await p.locator('#tab-documents').click();
  check(await text(t['settings.ocr.paddle_source']), `${at}: says where it comes from`);
  const name = { windows: t['settings.ocr.engine_windows'], missing: 'Tesseract' }[system];
  check(await p.locator('#ocrSystemName').textContent() === name, `${at}: names the system's own`);
  check(await p.locator('#ocrSystem').isChecked() && await p.locator('#ocrPaddle').isDisabled(), `${at}: not to be chosen before it is loaded`);
  check(!(await p.locator('#ocrRemove').isVisible()), `${at}: nothing to delete yet`);
  await shot('before');

  // why only one language is listed, and the way to more
  check(await p.locator('#ocrOpen').isVisible() === (system === 'windows'), `${at}: the button only on Windows`);
  if (system === 'windows') {
    await p.locator('#ocrPick').click();
    await p.waitForSelector('#ocrOnly:not([hidden])');
    check(await p.locator('#ocrOnly').textContent() === t['settings.ocr.only_windows'], `${at}: only installed languages`);
    await shot('languages');
    await p.locator('#ocrOpen').click();
    check(await p.evaluate(() => window.__mock.calls.some(([n]) => n === 'open_language_settings')), `${at}: opens the settings`);
    await p.evaluate(() => { window.__mock.added = [{ tag: 'en-US', name: 'English' }]; window.dispatchEvent(new Event('focus')); });
    await p.waitForFunction(() => document.querySelectorAll('#ocrList input').length === 2);
    check(true, `${at}: an added language shows up on return`);
    await p.locator('#ocrAuto').click();
    await p.waitForFunction(() => document.getElementById('ocrOnly').hidden);
  }

  // a download that breaks
  await p.locator('#ocrLoad').click();
  await p.waitForFunction(() => window.__mock.finish);
  await p.evaluate(() => window.__mock.tell('text-models-progress', { done: 5, total: 10 }));
  check(await text(t['settings.ocr.paddle_loading'].replace('{percent}', '50')), `${at}: shows how far it is`);
  check(await p.locator('#ocrLoad').isDisabled(), `${at}: loaded once at a time`);
  await p.evaluate(() => { const f = window.__mock.finish; window.__mock.finish = null; f('kaputt'); });
  await p.waitForFunction(() => document.getElementById('settingsNote').textContent === 'kaputt');
  check(await text(t['settings.ocr.paddle_source']) && await p.locator('#ocrLoad').isEnabled(), `${at}: can be tried again after an error`);

  // a good one: used right away
  await p.locator('#ocrLoad').click();
  await p.waitForFunction(() => window.__mock.finish);
  await p.evaluate(() => window.__mock.finish());
  check(await text(t['settings.ocr.paddle_languages']), `${at}: in use once loaded`);
  check(await p.locator('#ocrPaddle').isChecked() && !(await p.locator('#ocrLoad').isVisible()), `${at}: chosen, nothing left to load`);
  if (system === 'missing') {
    check(await p.locator('#ocrAddText').textContent() === t['settings.ocr.no_tesseract_paddle'], `${at}: says what Tesseract is still for`);
  }
  await shot('after');

  // there and back
  await p.locator('#ocrSystem').click();
  await p.waitForFunction(() => ui.settings.ocr_engine === 'system' && document.getElementById('ocrLoadText').textContent === '');
  await p.locator('#ocrPaddle').click();
  check(await text(t['settings.ocr.paddle_languages']), `${at}: switched there and back`);
  await p.locator('#ocrRemove').click();
  check(await text(t['settings.ocr.paddle_source']) && await p.locator('#ocrSystem').isChecked(), `${at}: deleted, the system's reads again`);
  check(errors.length === 0, `${at}: no errors ${errors.join(' ')}`);
  await context.close();
}

const browser = await chromium.launch();
await Promise.all([['de', 'windows'], ['en', 'windows'], ['de', 'missing'], ['fr', 'windows'], ['es', 'windows'], ['it', 'windows']].map(([l, s]) => run(browser, l, s)));
await browser.close();
console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
