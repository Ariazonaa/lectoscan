// The AirScan card of the settings, headless in Chromium with a made-up app interface (as
// after-save.mjs): switching on and off, a taken port, a wrong port, not announced. No server is
// started, the calls are only recorded.
//
// In the Playwright container (any system, no Lectoscan needed):
//   docker run --rm -v "$PWD:/src" -w /src/tools/app-test/mock mcr.microsoft.com/playwright:v1.66.1-noble \
//     sh -c 'npm i --no-save --no-audit --no-fund playwright@1.66.1 >/dev/null && node airscan.mjs /tmp/shots'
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

// The made-up interface: AirScan as the app answers it (port 8081 is taken, `window.__silent`:
// not announced), every call recorded in window.__mock.calls.
function mockInterface(init) {
  const calls = [];
  let stored = init.settings;
  let view = { running: false, name: '', port: 0, announced: false, error: null };
  window.__mock = { calls };
  const answer = {
    i18n: () => init.i18n,
    status: () => init.status,
    settings_get: () => stored,
    is_set_up: () => true,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [], start_scan: false, show_recent: false }),
    suggested_name: () => '2026-12-22 Dokument 4',
    part_sizes: () => [],
    target_choices: () => [],
    recent_list: () => [],
    scanner_ip: () => '192.0.2.10',
    airscan_get: () => view,
    airscan_set: ({ on, port }) => {
      if (port < 0 || port > 65535) throw init.i18n.strings['settings.auto.bad_port'];
      stored = { ...stored, airscan: { on, port } };
      const taken = on && port === 8081;
      view = {
        running: on && !taken,
        name: on && !taken ? 'ScanSnap iX1600 (Lectoscan, OFFICE)' : '',
        port: on && !taken ? port || 8080 : 0,
        announced: on && !taken && !window.__silent,
        error: taken ? init.i18n.strings['settings.airscan.port_taken'].replace('{port}', port) : null,
      };
      return view;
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

async function run(browser, lang, platform) {
  const strings = texts(lang);
  // as the app hands them out: the platform's own text first
  const t = { ...strings };
  for (const k of Object.keys(strings)) if (strings[`${k}.${platform}`]) t[k] = strings[`${k}.${platform}`];
  const s = JSON.parse(JSON.stringify(settings));
  s.language = lang;
  // as stored by a version without it
  delete s.airscan;
  const context = await browser.newContext({ viewport: { width: 1280, height: 840 }, deviceScaleFactor: 1 });
  const p = await context.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  await p.addInitScript(mockInterface, {
    i18n: { lang, strings: t },
    status: { state: 'connected', text: t['status.ready'], scanning: false, progress: null, scansnap_home: false, saving: false, device: null },
    settings: s,
  });
  await p.goto(pathToFileURL(join(ui, 'index.html')).href);
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  const last = () => p.evaluate(() => window.__mock.calls.filter(([n]) => n === 'airscan_set').map(([, a]) => a).pop());
  const state = (want) => p.waitForFunction((w) => document.getElementById('airState').textContent === w, want, { timeout: 5000 })
    .then(() => true, () => false);
  const bad = () => p.locator('#airState').evaluate((e) => e.classList.contains('err'));
  const shot = async (name) => {
    if (!shots) return;
    await p.locator('#airOn').scrollIntoViewIfNeeded();
    await p.screenshot({ path: join(shots, `airscan-${name}-${platform}-${lang}.png`) });
  };
  const what = `${lang} ${platform}`;

  await p.evaluate(() => openSettings());
  await p.locator('#tab-automation').click();
  check(!(await p.locator('#airOn').isChecked()), `${what}: off by default`);
  check(!(await p.locator('#airState').isVisible()), `${what}: no state while off`);
  check(await p.locator('#airWarning').isVisible() && (await p.locator('#airWarning').textContent()) === t['settings.airscan.warning'],
    `${what}: says that there is no password before it is switched on`);
  check(await p.getByText(t['settings.airscan.firewall']).isVisible(), `${what}: this system's firewall hint`);
  await shot('off');

  await p.locator('#airOn').click();
  check(await state(t['settings.airscan.running'].replace('{name}', 'ScanSnap iX1600 (Lectoscan, OFFICE)').replace('{port}', '8080')) && !(await bad()),
    `${what}: switched on at once, name and port shown`);
  check(JSON.stringify(await last()) === '{"on":true,"port":0}', `${what}: an empty port is the usual one`);
  await shot('on');

  await p.locator('#airPort').fill('8081');
  await p.locator('#airPort').blur();
  check(await state(t['settings.airscan.port_taken'].replace('{port}', '8081')) && await bad(), `${what}: a taken port is said`);
  check(await p.locator('#airOn').isChecked(), `${what}: the switch stays on, it is tried again`);
  await shot('taken');

  for (const wrong of ['70000', '-5', '80.5']) {
    await p.locator('#airPort').fill(wrong);
    await p.locator('#airPort').blur();
    await p.waitForFunction((w) => document.getElementById('settingsNote').textContent === w, t['settings.auto.bad_port']);
    check((await p.locator('#airPort').inputValue()) === '8081', `${what}: port ${wrong} refused, the stored one stays`);
    await p.evaluate(() => note(''));
  }

  await p.evaluate(() => { window.__silent = true; });
  await p.locator('#airPort').fill('8090');
  await p.locator('#airPort').blur();
  check(await state(t['settings.airscan.not_announced'].replace('{port}', '8090')), `${what}: not announced: how to add it`);
  await shot('silent');

  await p.locator('#airOn').click();
  check(await state('') && !(await p.locator('#airState').isVisible()), `${what}: switched off at once`);
  check((await last()).on === false && (await last()).port === 8090, `${what}: the port stays stored`);

  // the neighbours' button does not take the switch with it
  await p.evaluate(() => window.__mock.calls.length = 0);
  await p.locator('#autoSave').click();
  await p.waitForFunction(() => window.__mock.calls.some(([n]) => n === 'automation_set'));
  check(!(await last()), `${what}: applying the API settings leaves AirScan alone`);
  check(errors.length === 0, `${what}: no script errors ${errors.join('; ')}`);
  await context.close();
}

const browser = await chromium.launch();
try {
  for (const lang of ['de', 'en', 'fr', 'es', 'it']) for (const platform of ['windows', 'mac', 'linux']) await run(browser, lang, platform);
} finally {
  await browser.close();
}
console.log(failed ? `${failed} checks failed` : 'all checks passed');
process.exit(failed ? 1 : 0);
